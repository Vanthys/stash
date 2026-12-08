import 'package:material_ui/material_ui.dart';
import 'package:flutter_math_fork/flutter_math.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/note_markdown.dart';

Future<void> _pump(WidgetTester tester, String data, {bool compact = false}) {
  return tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SingleChildScrollView(
          child: NoteMarkdown(data: data, compact: compact),
        ),
      ),
    ),
  );
}

/// Includes formulas that failed to parse and show their fallback.
int _formulas(WidgetTester tester) => find.byType(Math).evaluate().length;

void main() {
  _largeNoteTests();
  testWidgets('inline and display math render', (tester) async {
    await _pump(
      tester,
      r'Euler: $e^{i\pi} + 1 = 0$, also \(a^2\) and $$\sum_k k$$ inline.',
    );
    expect(_formulas(tester), 3);
  });

  testWidgets('dollar amounts stay text', (tester) async {
    for (final text in [
      r'Lunch was $5 and dinner $10.',
      r'Somewhere in the $5-$10 range.',
      r'It costs 3$ or 4 $ here.',
      r'Total: $ 12.50 (was $ 15)',
    ]) {
      await _pump(tester, text);
      expect(_formulas(tester), 0, reason: text);
    }
  });

  testWidgets(r'\$ is a literal dollar', (tester) async {
    await _pump(tester, r'Costs \$5, not \$6.');
    expect(_formulas(tester), 0);
    expect(
      find.textContaining(r'Costs $5, not $6.', findRichText: true),
      findsOneWidget,
    );
  });

  testWidgets('math inside code stays code', (tester) async {
    await _pump(
      tester,
      'Write `\$x\$` like this:\n\n```\n\$\$\na\n\$\$\n```\n',
    );
    expect(_formulas(tester), 0);
  });

  testWidgets('display blocks: multi-line and one-line, both delimiters', (
    tester,
  ) async {
    await _pump(
      tester,
      'Before\n\n\$\$\n\\frac{a}{b}\n\$\$\n\n\\[ x = 1 \\]\n\n\$\$ y = 2 \$\$\n\nAfter',
    );
    expect(_formulas(tester), 3);
  });

  testWidgets('an unclosed \$\$ stays a paragraph', (tester) async {
    await _pump(tester, '\$\$\nnot closed');
    expect(_formulas(tester), 0);
  });

  testWidgets('invalid TeX falls back to its source text', (tester) async {
    await _pump(tester, r'Broken: $\frac{a$ here');
    expect(tester.takeException(), isNull);
    expect(find.text(r'$\frac{a$'), findsOneWidget);
  });

  testWidgets(
    'a long note in the compact card preview lays out without overflow',
    (tester) async {
      final long = List.generate(
        40,
        (i) =>
            '## Line $i\n\nSome text with \$x_$i\$ and\n\n\$\$\n\\int_0^1 f\n\$\$',
      ).join('\n\n');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: 160,
                height: 120,
                child: ClipRect(
                  child: OverflowBox(
                    alignment: Alignment.topLeft,
                    maxHeight: double.infinity,
                    child: NoteMarkdown(data: long, compact: true),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
      expect(tester.takeException(), isNull);
      expect(_formulas(tester), greaterThan(0));
    },
  );
}

void _largeNoteTests() {
  group('notePreview', () {
    test('short text is untouched', () {
      expect(notePreview('a\nb\nc'), 'a\nb\nc');
    });

    test('cuts at a line boundary', () {
      final text = List.generate(500, (i) => 'line $i').join('\n');
      final preview = notePreview(text, maxLines: 10);
      expect(preview, '${List.generate(10, (i) => 'line $i').join('\n')}\n');
    });

    test('a single huge line is capped', () {
      expect(notePreview('x' * 100000, maxChars: 100).length, 100);
    });

    test('char cap cuts back to the last full line', () {
      final text = List.filled(100, 'abcdefghi').join('\n');
      final preview = notePreview(text, maxChars: 25, maxLines: 40);
      expect(preview, 'abcdefghi\nabcdefghi\n');
    });
  });

  testWidgets('viewer sliver builds only the visible blocks', (tester) async {
    final text = List.generate(
      300,
      (i) => 'Paragraph $i with some text.',
    ).join('\n\n');
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: CustomScrollView(slivers: [NoteMarkdownSliver(data: text)]),
        ),
      ),
    );
    expect(
      find.textContaining('Paragraph 0 ', findRichText: true),
      findsOneWidget,
    );
    expect(
      find.textContaining('Paragraph 299 ', findRichText: true),
      findsNothing,
    );
    await tester.drag(find.byType(CustomScrollView), const Offset(0, -100000));
    await tester.pump();
    expect(
      find.textContaining('Paragraph 299 ', findRichText: true),
      findsOneWidget,
    );
  });
}
