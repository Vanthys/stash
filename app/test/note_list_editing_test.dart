import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/note_source.dart';

/// [before] with the caret at `|`, after pressing Enter, with the caret
/// shown as `|` again.
String _enter(String before) {
  final caret = before.indexOf('|');
  final text = before.replaceFirst('|', '');
  final old = TextEditingValue(
    text: text,
    selection: TextSelection.collapsed(offset: caret),
  );
  final typed = TextEditingValue(
    text: text.replaceRange(caret, caret, '\n'),
    selection: TextSelection.collapsed(offset: caret + 1),
  );
  final result = const ListContinuation().formatEditUpdate(old, typed);
  return result.text.replaceRange(
    result.selection.start,
    result.selection.start,
    '|',
  );
}

/// [before] with the selection between `[` and `]` (or the caret at `|`),
/// indented or outdented, shown the same way; null if it's no list.
String? _indent(String before, {required bool deeper}) {
  final TextSelection selection;
  String text;
  if (before.contains('|')) {
    final caret = before.indexOf('|');
    text = before.replaceFirst('|', '');
    selection = TextSelection.collapsed(offset: caret);
  } else {
    final start = before.indexOf('[');
    text = before.replaceFirst('[', '');
    final end = text.indexOf(']');
    text = text.replaceFirst(']', '');
    selection = TextSelection(baseOffset: start, extentOffset: end);
  }
  final result = indentListItems(
    TextEditingValue(text: text, selection: selection),
    deeper: deeper,
  );
  if (result == null) return null;
  final s = result.selection;
  if (s.isCollapsed) return result.text.replaceRange(s.start, s.start, '|');
  return result.text
      .replaceRange(s.end, s.end, ']')
      .replaceRange(s.start, s.start, '[');
}

void main() {
  group('Enter', () {
    test('continues bullets, numbers, tasks and quotes', () {
      expect(_enter('- one|'), '- one\n- |');
      expect(_enter('  * nested|'), '  * nested\n  * |');
      expect(_enter('1. first|'), '1. first\n2. |');
      expect(_enter('9) ninth|'), '9) ninth\n10) |');
      expect(_enter('- [x] done|'), '- [x] done\n- [ ] |');
      expect(_enter('> quoted|'), '> quoted\n> |');
      expect(_enter('> - in quote|'), '> - in quote\n> - |');
    });

    test('splits an item at the caret', () {
      expect(_enter('- one| two'), '- one\n- | two');
    });

    test('ends the list in an empty item', () {
      expect(_enter('- one\n- |'), '- one\n|');
      expect(_enter('- one\n- |\nafter'), '- one\n|\nafter');
      expect(_enter('> - a\n> - |'), '> - a\n> |');
      expect(_enter('> a\n> |'), '> a\n|');
    });

    test('leaves other lines, markers and code alone', () {
      expect(_enter('plain|'), 'plain\n|');
      expect(_enter('|- one'), '\n|- one');
      expect(_enter('```\n- code|\n```'), '```\n- code\n|\n```');
    });
  });

  group('Tab', () {
    test('indents and outdents list items', () {
      expect(_indent('- a\n- b|', deeper: true), '- a\n  - b|');
      expect(_indent('1. a\n2. b|', deeper: true), '1. a\n   2. b|');
      expect(_indent('- a\n  - b|', deeper: false), '- a\n- b|');
      expect(_indent('> - a|', deeper: true), '>   - a|');
    });

    test('moves every item in a selection', () {
      expect(_indent('[- a\n- b]', deeper: true), '[  - a\n  - b]');
      expect(
        _indent('[  - a\ntext\n  - b]', deeper: false),
        '[- a\ntext\n- b]',
      );
    });

    test('is no list action outside lists', () {
      expect(_indent('plain|', deeper: true), isNull);
      // A top-level item can't go further out, but Tab stays in the list.
      expect(_indent('- a|', deeper: false), '- a|');
    });

    testWidgets('Tab indents in a list and moves focus elsewhere', (
      tester,
    ) async {
      final controller = NoteSourceController(text: '- a\n- b');
      final next = FocusNode();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Column(
              children: [
                NoteSourceField(
                  controller: controller,
                  child: TextField(controller: controller, maxLines: null),
                ),
                TextField(focusNode: next),
              ],
            ),
          ),
        ),
      );
      await tester.tap(find.byType(TextField).first);
      await tester.pump();
      controller.selection = const TextSelection.collapsed(offset: 7);
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pump();
      expect(controller.text, '- a\n  - b');

      controller.selection = const TextSelection.collapsed(offset: 0);
      controller.text = 'plain';
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pump();
      expect(controller.text, 'plain');
      expect(next.hasFocus, isTrue);
    });
  });
}
