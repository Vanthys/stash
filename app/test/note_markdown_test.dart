import 'dart:typed_data';

import 'package:flutter/services.dart';
import 'package:flutter/gestures.dart'
    show PointerDeviceKind, kPrimaryMouseButton;
import 'package:flutter/rendering.dart' show SelectedContent;
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/features/home/item_card.dart';
import 'package:stash/src/features/home/math_formula.dart';
import 'package:stash/src/features/home/math_selection.dart';
import 'package:stash/src/features/home/note_markdown.dart';
import 'package:stash/src/features/home/note_syntax.dart';
import 'package:stash/src/rust/api/math.dart' show MathLayout, MathOutline;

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

int _formulas(WidgetTester tester) =>
    find.byType(MathFormula).evaluate().length;

/// Stands in for the bridge: half an em per character of source, failing on
/// `bad` and on unbalanced braces.
MathLayout? _fakeLayout(
  String source, {
  required bool latex,
  required bool display,
}) {
  final open = '{'.allMatches(source).length;
  if (source == 'bad' || open != '}'.allMatches(source).length) return null;
  return MathLayout(
    width: source.length / 2,
    height: 1.2,
    baseline: 0.9,
    glyphIds: Uint16List(0),
    glyphs: Float32List(0),
    rects: Float32List(0),
    lines: Float32List(0),
  );
}

void main() {
  setUp(() {
    layoutMath = _fakeLayout;
    mathGlyphOutline = (_) =>
        MathOutline(verbs: Uint8List(0), points: Float32List(0));
  });

  _largeNoteTests();
  _copyTests();
  _typstTests();

  testWidgets('a link within the note says it can\'t open', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SelectionArea(
            child: CustomScrollView(
              slivers: [NoteMarkdownSliver(data: 'See [the block](#block).')],
            ),
          ),
        ),
      ),
    );
    await tester.tapOnText(find.textRange.ofSubstring('the block'));
    await tester.pump();
    expect(tester.takeException(), isNull);
    expect(find.text('Could not open link'), findsOneWidget);
  });

  testWidgets('list items drop the padding after their number', (tester) async {
    await _pump(tester, '1.  Bird\n2.  McHale\n\n- [ ]  task');
    final texts = tester
        .widgetList<RichText>(find.byType(RichText))
        .map((t) => t.text.toPlainText());
    expect(texts, containsAll(['Bird', 'McHale', 'task']));
  });
  testWidgets('a formula is its layout times the text size, on the baseline', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Material(
          child: Text.rich(
            TextSpan(
              style: const TextStyle(fontSize: 20),
              children: [
                const TextSpan(text: 'Area '),
                WidgetSpan(
                  alignment: PlaceholderAlignment.baseline,
                  baseline: TextBaseline.alphabetic,
                  child: MathFormula(
                    _fakeLayout('pi r^2', latex: false, display: false)!,
                    style: const TextStyle(fontSize: 20),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    final formula = tester.renderObject<RenderBox>(find.byType(MathFormula));
    expect(formula.size, const Size(60, 24));
    expect(
      formula.getDryBaseline(formula.constraints, TextBaseline.alphabetic),
      closeTo(18, 0.01),
    );
  });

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

/// Selects the whole note with Ctrl+A, copies it with Ctrl+C (or the menu's
/// copy under [copyMathAsLatex]) and returns the clipboard text.
Future<String?> _copyAll(
  WidgetTester tester,
  String data, {
  bool asLatex = false,
}) async {
  String? clipboard;
  tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
    SystemChannels.platform,
    (call) async {
      if (call.method == 'Clipboard.setData') {
        clipboard = (call.arguments as Map)['text'] as String?;
      }
      return null;
    },
  );
  addTearDown(
    () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      null,
    ),
  );
  final focus = FocusNode();
  addTearDown(focus.dispose);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: SelectionArea(
          focusNode: focus,
          child: CustomScrollView(slivers: [NoteMarkdownSliver(data: data)]),
        ),
      ),
    ),
  );
  focus.requestFocus();
  await tester.pump();
  await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
  await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
  if (!asLatex) await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
  await tester.pump();
  if (asLatex) {
    final copy = tester
        .state<SelectableRegionState>(find.byType(SelectableRegion))
        .contextMenuButtonItems
        .firstWhere((item) => item.type == ContextMenuButtonType.copy);
    copyMathAsLatex(copy.onPressed!);
    await tester.pump();
  }
  return clipboard;
}

/// Stands in for the bridge: knows a few formulas, fails on `bad`.
String? _fakeTypst(String typst) => switch (typst) {
  'a/b' => r'\frac{a}{b}',
  'x^2' => 'x^{2}',
  'bad' => null,
  _ => typst,
};

void _typstTests() {
  setUp(() => typstToLatex = _fakeTypst);

  test('a note is Typst unless its math has LaTeX commands or braces', () {
    expect(noteUsesTypstMath(r'Area $pi r^2$'), isTrue);
    expect(noteUsesTypstMath(r'Area $\pi r^2$'), isFalse);
    expect(noteUsesTypstMath(r'Index $x_{12}$'), isFalse);
    expect(noteUsesTypstMath('No math, just \$5 and \$10.'), isFalse);
  });

  testWidgets('Typst and LaTeX math lay out as written', (tester) async {
    final seen = <(String, bool)>[];
    layoutMath = (source, {required latex, required display}) {
      seen.add((source, latex));
      return _fakeLayout(source, latex: latex, display: display);
    };
    await _pump(tester, r'Half: $a/b$');
    await _pump(tester, r'Half: $\frac{a}{b}$');
    expect(seen, [('a/b', false), (r'\frac{a}{b}', true)]);
  });

  testWidgets('LaTeX math is not translated', (tester) async {
    typstToLatex = (typst) => fail('translated $typst');
    await _pump(tester, r'Half: $\frac{a}{b}$');
    expect(_formulas(tester), 1);
  });

  testWidgets('a paragraph of \$ x \$ is Typst display math', (tester) async {
    await _pump(tester, 'Before\n\n\$ a/b \$\n\nAfter');
    expect(_formulas(tester), 1);
  });

  testWidgets('in a LaTeX note, \$ x \$ stays text', (tester) async {
    await _pump(tester, '\$\\alpha\$\n\n\$ 5 or 10 \$');
    expect(_formulas(tester), 1);
    expect(find.textContaining(r'$ 5 or 10 $', findRichText: true), findsOne);
  });

  testWidgets('a formula that does not lay out shows its source', (
    tester,
  ) async {
    await _pump(tester, r'Broken $bad$ here');
    expect(_formulas(tester), 0);
    expect(find.text(r'$bad$'), findsOneWidget);
  });

  testWidgets('Typst math copies as written or as LaTeX', (tester) async {
    const note = 'Square \$x^2\$.\n\n\$ a/b \$';
    expect(await _copyAll(tester, note), 'Square \$x^2\$.\n\$ a/b \$\n');
    expect(
      await _copyAll(tester, note, asLatex: true),
      'Square \$x^{2}\$.\n\$\$\\frac{a}{b}\$\$\n',
    );
  });
}

void _copyTests() {
  testWidgets(
    'triple-clicking a sentence selects it with its inline formula',
    variant: TargetPlatformVariant.only(TargetPlatform.windows),
    (tester) async {
      SelectedContent? selected;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SelectionArea(
              onSelectionChanged: (content) => selected = content,
              child: CustomScrollView(
                slivers: [
                  NoteMarkdownSliver(
                    data: 'Before \$\\alpha\$ after.\n\nNext line.',
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      final word =
          tester.getTopLeft(find.textContaining('Before', findRichText: true)) +
          const Offset(10, 8);
      final mouse = await tester.startGesture(
        word,
        kind: PointerDeviceKind.mouse,
        buttons: kPrimaryMouseButton,
      );
      for (var click = 1; click < 3; click++) {
        await mouse.up();
        await tester.pump(const Duration(milliseconds: 30));
        await mouse.down(word);
      }
      await mouse.up();
      await tester.pumpAndSettle();
      expect(selected?.plainText, startsWith('Before \$\\alpha\$ after.'));
    },
  );

  // Selecting nothing there tripped an assertion in Flutter's scroll view.
  testWidgets(
    'double-clicking beside a display formula selects it',
    variant: TargetPlatformVariant.only(TargetPlatform.windows),
    (tester) async {
      SelectedContent? selected;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SelectionArea(
              onSelectionChanged: (content) => selected = content,
              child: CustomScrollView(
                slivers: [NoteMarkdownSliver(data: '\$\$\n\\int f\n\$\$')],
              ),
            ),
          ),
        ),
      );
      final formula = tester.getRect(find.byType(MathFormula));
      final beside = Offset(formula.left - 40, formula.center.dy);
      final mouse = await tester.startGesture(
        beside,
        kind: PointerDeviceKind.mouse,
        buttons: kPrimaryMouseButton,
      );
      await mouse.up();
      await tester.pump(const Duration(milliseconds: 50));
      await mouse.down(beside);
      await mouse.up();
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(selected?.plainText, startsWith(r'$$'));
    },
  );

  testWidgets('a selection copies across blocks, one line each', (
    tester,
  ) async {
    expect(
      await _copyAll(tester, '# Title\n\nFirst paragraph.\n\nSecond one.'),
      'Title\nFirst paragraph.\nSecond one.\n',
    );
  });

  testWidgets('math copies as its source', (tester) async {
    expect(
      await _copyAll(tester, 'Inline \$x^2\$ here.\n\n\$\$\n\\int f\n\$\$'),
      'Inline \$x^2\$ here.\n\$\$\n\\int f\n\$\$\n',
    );
  });

  testWidgets('list items copy with their markers', (tester) async {
    expect(
      await _copyAll(tester, '- one\n- two\n\n1. first'),
      '• one\n• two\n1. first\n',
    );
  });

  testWidgets('tasks, tables and code blocks render', (tester) async {
    await _pump(
      tester,
      '- [x] done\n- [ ] open\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n```\ncode here\n```',
    );
    expect(find.byIcon(Icons.check_box_outlined), findsOneWidget);
    expect(find.byIcon(Icons.check_box_outline_blank), findsOneWidget);
    expect(find.text('a'), findsOneWidget);
    expect(find.text('2'), findsOneWidget);
    expect(find.text('code here'), findsOneWidget);
  });

  testWidgets('a table cell holds a root and stretched delimiters', (
    tester,
  ) async {
    const data =
        '| a | formula |\n|---|---|\n'
        r'| root | $\sqrt{x^2 + 1}$ |'
        '\n'
        r'| pair | $\left( \frac{a}{b} \right)$ |';
    for (final compact in [false, true]) {
      await _pump(tester, data, compact: compact);
      expect(tester.takeException(), isNull);
      expect(_formulas(tester), 2);
    }
    final root = tester.getRect(find.byType(MathFormula).first);
    final cellText = tester.getRect(find.text('root'));
    expect(root.width, greaterThan(20));
    // The formula's column starts after the first column.
    expect(root.left, greaterThan(cellText.right));
  });
}

void _largeNoteTests() {
  group('notePreview', () {
    test('keeps a display formula at the cut whole', () {
      final body = List.filled(30, 'x +').join('\n');
      for (final formula in [
        '\$\$\n$body\n\$\$',
        '\\[\n$body\n\\]',
        '\$ $body\ny \$',
      ]) {
        final text = 'intro\n\n$formula\n\nafter';
        expect(notePreview(text, maxLines: 10), 'intro\n\n$formula');
        expect(notePreview(text, maxChars: 40), 'intro\n\n$formula');
      }
      final line = '\$\$${'x + ' * 50}y\$\$';
      expect(notePreview('$line\nafter', maxChars: 40), line);
    });

    test('cuts a formula that is unclosed, too long or already over', () {
      final lines = List.filled(30, 'x +').join('\n');
      expect(notePreview('\$\$\n$lines', maxLines: 3), '\$\$\nx +\nx +\n');
      final long = '\$\$\n${'x + ' * 5000}\n\$\$';
      expect(notePreview(long, maxChars: 100), '\$\$\n');
      expect(
        notePreview('\$\$\nx\n\$\$\n$lines', maxLines: 4),
        '\$\$\nx\n\$\$\nx +\n',
      );
    });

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
    await tester.scrollUntilVisible(
      find.textContaining('Paragraph 299 ', findRichText: true),
      2000,
      scrollable: find.byType(Scrollable),
    );
    expect(
      find.textContaining('Paragraph 299 ', findRichText: true),
      findsOneWidget,
    );
  });
}
