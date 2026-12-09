import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/note_source.dart';

/// The marks of [kind] in [text], as the text they cover.
List<String> _marked(String text, SourceKind kind) => [
  for (final m in scanNoteSource(text))
    if (m.kind == kind) text.substring(m.start, m.end),
];

void main() {
  group('scanner', () {
    test('headings with their level, markers dimmed', () {
      final marks = scanNoteSource('# Title\n### Small');
      expect(
        marks.where((m) => m.kind == SourceKind.heading).map((m) => m.level),
        [1, 3],
      );
      expect(_marked('# Title', SourceKind.markup), ['# ']);
      expect(_marked('#hashtag', SourceKind.heading), isEmpty);
    });

    test('bold, italic and strikethrough', () {
      const text = 'a **b** *c* _d_ ~~e~~ snake_case_name';
      expect(_marked(text, SourceKind.strong), ['**b**']);
      expect(_marked(text, SourceKind.emphasis), ['*c*', '_d_']);
      expect(_marked(text, SourceKind.strike), ['~~e~~']);
    });

    test('code spans keep their text out of other markup', () {
      const text = 'run `a *b* c` now';
      expect(_marked(text, SourceKind.code), ['`a *b* c`']);
      expect(_marked(text, SourceKind.emphasis), isEmpty);
    });

    test('fenced code runs to the closing fence', () {
      const text = 'x\n```dart\nvar *a* = 1;\n```\ny';
      expect(_marked(text, SourceKind.codeBlock), [
        '```dart\nvar *a* = 1;\n```',
      ]);
      expect(_marked(text, SourceKind.emphasis), isEmpty);
    });

    test('indented code after a blank line, but not inside a list', () {
      expect(_marked('text\n\n    code\n    more', SourceKind.codeBlock), [
        '    code\n    more',
      ]);
      expect(_marked('- item\n\n    continued', SourceKind.codeBlock), isEmpty);
    });

    test('setext headings and closing hashes', () {
      final marks = scanNoteSource('Title\n===\n\nSub\n---');
      expect(
        marks.where((m) => m.kind == SourceKind.heading).map((m) => m.level),
        [1, 2],
      );
      expect(_marked('- item\n---', SourceKind.heading), isEmpty);
      expect(_marked('## Closed ##', SourceKind.markup), ['## ', ' ##']);
    });

    test('bold italic, tables and bare links', () {
      expect(_marked('a ***b*** c', SourceKind.strong), ['***b***']);
      expect(_marked('a ***b*** c', SourceKind.emphasis), ['***b***']);
      const table = '| A | B |\n|---|--:|\n| 1 | 2 |';
      expect(_marked(table, SourceKind.strong), ['| A | B |']);
      expect(_marked(table, SourceKind.markup), [
        '|', '|', '|', //
        '|---|--:|',
        '|', '|', '|',
      ]);
      expect(_marked('see https://a.b/c.', SourceKind.link), ['https://a.b/c']);
      expect(_marked('at <https://a.b>', SourceKind.link), ['https://a.b']);
    });

    test('math follows the reader, so prices stay text', () {
      expect(_marked(r'Area $x^2$ here', SourceKind.math), [r'$x^2$']);
      expect(_marked(r'costs $5 and $10', SourceKind.math), isEmpty);
      expect(_marked('\$\$\na/b\n\$\$', SourceKind.math), [
        r'$$',
        'a/b',
        r'$$',
      ]);
      expect(_marked('\$ sum_i x_i \$', SourceKind.math), [r'$ sum_i x_i $']);
      expect(_marked('\$ a\n  = b \$', SourceKind.math), [r'$ a', r'  = b $']);
      // Never closed: stays text, like in the reader.
      expect(_marked('\$\$\na/b', SourceKind.math), isEmpty);
      expect(_marked(r'$ 5 or $ 10', SourceKind.math), isEmpty);
    });

    test('lists, tasks and quotes', () {
      expect(_marked('- item', SourceKind.structure), ['- ']);
      expect(_marked('2. item', SourceKind.structure), ['2. ']);
      expect(_marked('- [x] done', SourceKind.structure), ['- [x] ']);
      expect(_marked('> - quoted', SourceKind.structure), ['> ', '- ']);
      expect(_marked('---', SourceKind.markup), ['---']);
    });

    test('links show their label, the address dimmed', () {
      const text = 'see [docs](https://x.y/z) or https://a.b';
      expect(_marked(text, SourceKind.link), ['docs', 'https://a.b']);
      expect(_marked(text, SourceKind.markup), ['[', '](https://x.y/z)']);
    });
  });

  group('controller', () {
    const sample =
        '# Title\n\nSome **bold** and `code`, \$x^2\$.\n\n'
        '```\nblock\n```\n- [ ] task\n> quote [l](u)';

    String spelled(TextSpan span) =>
        span.toPlainText(includeSemanticsLabels: false);

    testWidgets('a code block is shaded across the full width', (tester) async {
      final controller = NoteSourceController(text: 'a\n```\nx\n```\nb');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 400,
              child: NoteSourceBlocks(
                controller: controller,
                child: TextField(controller: controller, maxLines: null),
              ),
            ),
          ),
        ),
      );
      final painter = tester.renderObject(
        find
            .descendant(
              of: find.byType(NoteSourceBlocks),
              matching: find.byType(CustomPaint),
            )
            .first,
      );
      final editable = tester.allRenderObjects
          .whereType<RenderEditable>()
          .first;
      final origin = tester.getTopLeft(find.byType(NoteSourceBlocks));
      double top(int offset) =>
          editable
              .localToGlobal(
                editable
                    .getLocalRectForCaret(TextPosition(offset: offset))
                    .topLeft,
              )
              .dy -
          origin.dy;
      final left = editable.localToGlobal(Offset.zero).dx - origin.dx;
      // Lines 2 to 4 (the fences and `x`) are covered, from edge to edge.
      final line = top(2) - top(0);
      expect(
        painter,
        paints..something((method, arguments) {
          if (method != #drawRRect) return false;
          final rect = (arguments.first as RRect).outerRect;
          expect(rect.left, left - 6);
          expect(rect.right, left + editable.size.width + 6);
          expect(rect.top, moreOrLessEquals(top(0) + line, epsilon: 3));
          expect(rect.height, moreOrLessEquals(line * 3, epsilon: 1));
          return true;
        }),
      );
    });

    testWidgets('spans spell out the text exactly', (tester) async {
      final controller = NoteSourceController(text: sample);
      late BuildContext context;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (c) {
              context = c;
              return const SizedBox();
            },
          ),
        ),
      );
      var span = controller.buildTextSpan(
        context: context,
        style: const TextStyle(fontSize: 16),
        withComposing: true,
      );
      expect(spelled(span), sample);

      // Composing text cuts across marks without changing the text.
      controller.value = TextEditingValue(
        text: sample,
        composing: const TextRange(start: 12, end: 20),
      );
      span = controller.buildTextSpan(
        context: context,
        style: const TextStyle(fontSize: 16),
        withComposing: true,
      );
      expect(spelled(span), sample);
      final underlined = <String>[];
      span.visitChildren((child) {
        final decoration = child.style?.decoration;
        if (decoration != null &&
            decoration.contains(TextDecoration.underline)) {
          underlined.add((child as TextSpan).text!);
        }
        return true;
      });
      expect(underlined.join(), sample.substring(12, 20));
    });

    testWidgets('the caret stays after spaces typed behind a heading mark', (
      tester,
    ) async {
      // With a line below, the caret before the break used to fall back to
      // right after the `#`.
      final controller = NoteSourceController(text: '#  \nText below');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: TextField(controller: controller, maxLines: null),
          ),
        ),
      );
      final editable = tester.allRenderObjects
          .whereType<RenderEditable>()
          .first;
      double x(int offset) =>
          editable.getLocalRectForCaret(TextPosition(offset: offset)).left;
      expect(x(2), greaterThan(x(1)));
      expect(x(3), greaterThan(x(2)));
    });

    testWidgets('typing in a styled field keeps working', (tester) async {
      final controller = NoteSourceController();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: TextField(controller: controller, maxLines: null),
          ),
        ),
      );
      await tester.enterText(find.byType(TextField), sample);
      await tester.pump();
      expect(controller.text, sample);
      expect(tester.takeException(), isNull);
    });
  });
}
