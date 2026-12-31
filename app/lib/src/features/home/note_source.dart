import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/ui/corners.dart';
import '../../core/ui/fonts.dart';

/// A text controller that styles a note's source as it's typed: larger
/// headings, bold, italic, code, links and math in colour. The text itself
/// is never changed, so typing, input methods, selection and undo stay the
/// text field's own. Markup stays visible, only dimmed.
class NoteSourceController extends TextEditingController {
  NoteSourceController({super.text});

  String? _scanned;
  List<SourceMark> _marks = const [];

  /// The marks for the current text. Moving the cursor rebuilds the field
  /// too; only a text change rescans.
  List<SourceMark> get marks {
    if (!identical(text, _scanned)) {
      _marks = scanNoteSource(text);
      _scanned = text;
    }
    return _marks;
  }

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    final composing = withComposing && value.isComposingRangeValid
        ? value.composing
        : TextRange.empty;
    return TextSpan(
      style: style,
      children: _spans(text, marks, composing, _Palette.of(context, style)),
    );
  }
}

enum SourceKind {
  heading,
  strong,
  emphasis,
  strike,
  code,

  /// A fenced or indented code block, from its first line to its last. The
  /// field paints its background across the full width; see
  /// [NoteSourceField].
  codeBlock,
  math,
  link,

  /// Syntax that's dimmed: `#`, `**`, fences, a link's address.
  markup,

  /// Structure that's coloured: list bullets, task boxes, quote bars.
  structure,
}

/// A styled stretch of the source, from [start] to [end] (exclusive).
class SourceMark {
  final int start;
  final int end;
  final SourceKind kind;

  /// The heading level, 1 to 6, for [SourceKind.heading].
  final int level;

  const SourceMark(this.start, this.end, this.kind, [this.level = 0]);

  @override
  String toString() => '${kind.name}$level[$start,$end)';
}

/// The marks for [text], line by line. Follows the reader's rules where it
/// matters for what's shown: math uses the same `$` rules, so prices stay
/// plain, and an unclosed block stays plain text.
List<SourceMark> scanNoteSource(String text) {
  final marks = <SourceMark>[];
  final lines = text.split('\n');
  final starts = List<int>.filled(lines.length, 0);
  for (var i = 1; i < lines.length; i++) {
    starts[i] = starts[i - 1] + lines[i - 1].length + 1;
  }
  int endOf(int i) => starts[i] + lines[i].length;
  void whole(int i, SourceKind kind) {
    if (lines[i].isNotEmpty) marks.add(SourceMark(starts[i], endOf(i), kind));
  }

  bool blank(int i) => lines[i].trim().isEmpty;
  // Whether line i continues a list item, where indentation means nesting
  // rather than code.
  var inList = false;

  var i = 0;
  while (i < lines.length) {
    final line = lines[i];

    final fence = _fence.firstMatch(line);
    if (fence != null) {
      // Code runs to the closing fence, or to the end like the reader.
      final marker = fence[1]!;
      final close = RegExp(
        '^ {0,3}${RegExp.escape(marker[0])}{${marker.length},}\\s*\$',
      );
      var last = i + 1;
      while (last < lines.length && !close.hasMatch(lines[last])) {
        last++;
      }
      final end = last < lines.length ? last : lines.length - 1;
      marks.add(SourceMark(starts[i], endOf(end), SourceKind.codeBlock));
      whole(i, SourceKind.markup);
      if (last < lines.length) whole(last, SourceKind.markup);
      inList = false;
      i = end + 1;
      continue;
    }

    // Indented code: four spaces after a blank line, outside a list.
    if (_indentedCode.hasMatch(line) && (i == 0 || blank(i - 1)) && !inList) {
      var last = i;
      for (var j = i + 1; j < lines.length; j++) {
        if (_indentedCode.hasMatch(lines[j])) {
          last = j;
        } else if (!blank(j)) {
          break;
        }
      }
      marks.add(SourceMark(starts[i], endOf(last), SourceKind.codeBlock));
      i = last + 1;
      continue;
    }

    final math = _mathBlockEnd(lines, i);
    if (math != null) {
      for (var j = i; j <= math; j++) {
        whole(j, SourceKind.math);
      }
      inList = false;
      i = math + 1;
      continue;
    }

    if (blank(i)) {
      // A list goes on after a blank line only with an indented line.
      if (inList && i + 1 < lines.length) {
        inList =
            lines[i + 1].startsWith(RegExp(r'[ \t]')) ||
            _listItem.matchAsPrefix(lines[i + 1]) != null;
      }
      i++;
      continue;
    }

    // Setext: a line of text underlined with `===` or `---`.
    if (i + 1 < lines.length &&
        _setext.hasMatch(lines[i + 1]) &&
        _heading.firstMatch(line) == null &&
        _quote.matchAsPrefix(line) == null &&
        _listItem.matchAsPrefix(line) == null &&
        !_rule.hasMatch(line)) {
      final level = lines[i + 1].trim().startsWith('=') ? 1 : 2;
      marks.add(SourceMark(starts[i], endOf(i), SourceKind.heading, level));
      _scanInline(line, starts[i], 0, marks);
      whole(i + 1, SourceKind.markup);
      inList = false;
      i += 2;
      continue;
    }

    if (_rule.hasMatch(line)) {
      whole(i, SourceKind.markup);
      inList = false;
      i++;
      continue;
    }

    final table = _tableEnd(lines, i);
    if (table != null) {
      for (var j = i; j <= table; j++) {
        if (j == i + 1) {
          whole(j, SourceKind.markup);
          continue;
        }
        if (j == i) {
          marks.add(SourceMark(starts[j], endOf(j), SourceKind.strong));
        }
        for (final pipe in _pipe.allMatches(lines[j])) {
          marks.add(
            SourceMark(
              starts[j] + pipe.end - 1,
              starts[j] + pipe.end,
              SourceKind.markup,
            ),
          );
        }
        _scanInline(lines[j], starts[j], 0, marks);
      }
      inList = false;
      i = table + 1;
      continue;
    }

    var from = 0;
    final heading = _heading.firstMatch(line);
    if (heading != null) {
      final level = heading[1]!.length;
      marks.add(SourceMark(starts[i], endOf(i), SourceKind.heading, level));
      marks.add(
        SourceMark(starts[i], starts[i] + heading.end, SourceKind.markup),
      );
      from = heading.end;
      final closing = _closingHashes.firstMatch(line.substring(from));
      if (closing != null) {
        marks.add(
          SourceMark(
            starts[i] + from + closing.start,
            endOf(i),
            SourceKind.markup,
          ),
        );
      }
      inList = false;
    } else {
      final quote = _quote.matchAsPrefix(line);
      if (quote != null) {
        marks.add(
          SourceMark(starts[i], starts[i] + quote.end, SourceKind.structure),
        );
        from = quote.end;
      }
      final item = _listItem.matchAsPrefix(line, from);
      if (item != null) {
        marks.add(
          SourceMark(
            starts[i] + from,
            starts[i] + item.end,
            SourceKind.structure,
          ),
        );
        from = item.end;
        inList = true;
      } else if (!line.startsWith(RegExp(r'[ \t]'))) {
        // A paragraph line right under an item still continues it.
        inList = inList && i > 0 && !blank(i - 1);
      }
    }
    _scanInline(line, starts[i], from, marks);
    i++;
  }
  return marks;
}

final _fence = RegExp(r'^ {0,3}(`{3,}|~{3,})');
final _indentedCode = RegExp(r'^(?: {4}|\t)');
final _heading = RegExp(r'^ {0,3}(#{1,6})(?:[ \t]+|$)');
final _closingHashes = RegExp(r'(?:^|[ \t]+)#+[ \t]*$');
final _setext = RegExp(r'^ {0,3}(?:=+|-+)[ \t]*$');
final _rule = RegExp(r'^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$');
final _quote = RegExp(r' {0,3}(?:>[ \t]?)+');
final _listItem = RegExp(
  r'[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+(?:\[[ xX]\][ \t]+)?',
);
final _tableDivider = RegExp(
  r'^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)+\|?[ \t]*$',
);
final _pipe = RegExp(r'(?<!\\)\|');

/// The last row of a table whose header is line [i], or null if line [i]
/// doesn't start one: a row with pipes, then a divider like `|---|:--|`.
int? _tableEnd(List<String> lines, int i) {
  if (i + 1 >= lines.length ||
      !lines[i].contains('|') ||
      !_tableDivider.hasMatch(lines[i + 1])) {
    return null;
  }
  var last = i + 1;
  while (last + 1 < lines.length &&
      lines[last + 1].trim().isNotEmpty &&
      lines[last + 1].contains('|')) {
    last++;
  }
  return last;
}

/// The last line of a display formula starting at line [i], or null if
/// there's none there or it's never closed, as the reader sees it.
int? _mathBlockEnd(List<String> lines, int i) {
  final line = lines[i];
  final latex = RegExp(r'^ {0,3}(\$\$|\\\[)(.*)$').firstMatch(line);
  if (latex != null) {
    final close = latex[1] == r'$$' ? r'$$' : r'\]';
    if (latex[2]!.trimRight().endsWith(close)) return i;
    for (var j = i + 1; j < lines.length; j++) {
      if (lines[j].trimRight().endsWith(close)) return j;
    }
    return null;
  }
  // Typst: `$ x $` as its own paragraph, possibly over several lines.
  if (!RegExp(r'^ {0,3}\$(\s|$)').hasMatch(line)) return null;
  bool closes(String l) => RegExp(r'\s\$$').hasMatch(l.trimRight());
  final rest = line.trimLeft().substring(1);
  if (rest.trim().isNotEmpty && closes(line)) return i;
  for (var j = i + 1; j < lines.length && lines[j].trim().isNotEmpty; j++) {
    if (lines[j].trim() == r'$' || closes(lines[j])) return j;
  }
  return null;
}

/// Inline math, as in the reader: `$$…$$`, `\[…\]`, `\(…\)`, and `$…$` with
/// no space inside and no digit after, so `$5 and $10` stays text.
final _inlineMath = RegExp(
  r'\$\$[^\n]+?\$\$'
  r'|\\\[[^\n]+?\\\]'
  r'|\\\([^\n]+?\\\)'
  r'|\$(?![\s$])(?:\\.|[^\\\n$])*?[^\s\\$]\$(?!\d)',
);
final _codeSpan = RegExp(r'(`+)(.+?)\1');
final _escape = RegExp(r'\\[^\sA-Za-z0-9]');
final _link = RegExp(r'!?\[([^\]\n]+)\](\([^)\s]+(?:\s+"[^"\n]*")?\))');
// No trailing punctuation: `see https://a.b.` links `https://a.b`.
final _url = RegExp(r"""<?https?://[^\s<>()\[\]]*[^\s<>()\[\].,;:!?'"]>?""");
final _strongEmphasis = RegExp(r'(\*\*\*|___)(?=\S)(.+?)(?<=\S)\1');
final _strong = RegExp(r'(\*\*|__)(?=\S)(.+?)(?<=\S)\1');
final _emphasis = RegExp(
  r'(?<![*\\])\*(?![\s*])(.+?)(?<![\s\\*])\*(?!\*)'
  r'|(?<![\w_\\])_(?![\s_])(.+?)(?<![\s_\\])_(?![\w_])',
);
final _strike = RegExp(r'~~(?=\S)(.+?)(?<=\S)~~');

void _scanInline(String line, int base, int from, List<SourceMark> marks) {
  if (from >= line.length) return;
  // Code, math and escapes take their text out of other markup.
  final taken = <(int, int)>[];
  bool free(int s, int e) => taken.every((t) => e <= t.$1 || s >= t.$2);
  void mark(int s, int e, SourceKind kind) =>
      marks.add(SourceMark(base + s, base + e, kind));

  for (final m in _codeSpan.allMatches(line, from)) {
    if (!free(m.start, m.end)) continue;
    taken.add((m.start, m.end));
    final ticks = m[1]!.length;
    mark(m.start, m.end, SourceKind.code);
    mark(m.start, m.start + ticks, SourceKind.markup);
    mark(m.end - ticks, m.end, SourceKind.markup);
  }
  for (final m in _escape.allMatches(line, from)) {
    if (free(m.start, m.end)) taken.add((m.start, m.end));
  }
  for (final m in _inlineMath.allMatches(line, from)) {
    if (!free(m.start, m.end)) continue;
    taken.add((m.start, m.end));
    mark(m.start, m.end, SourceKind.math);
  }
  for (final m in _link.allMatches(line, from)) {
    if (!free(m.start, m.end)) continue;
    final label = m.start + m[0]!.indexOf('[') + 1;
    final address = m.end - m[2]!.length;
    mark(m.start, label, SourceKind.markup);
    mark(label, address - 1, SourceKind.link);
    mark(address - 1, m.end, SourceKind.markup);
    taken.add((address, m.end));
  }
  for (final m in _url.allMatches(line, from)) {
    if (!free(m.start, m.end)) continue;
    final angled = m[0]!.startsWith('<') && m[0]!.endsWith('>');
    if (angled) {
      mark(m.start, m.start + 1, SourceKind.markup);
      mark(m.end - 1, m.end, SourceKind.markup);
      mark(m.start + 1, m.end - 1, SourceKind.link);
    } else {
      final start = m[0]!.startsWith('<') ? m.start + 1 : m.start;
      final end = m[0]!.endsWith('>') ? m.end - 1 : m.end;
      mark(start, end, SourceKind.link);
    }
  }
  void delimited(RegExp pattern, SourceKind kind, int Function(Match) width) {
    for (final m in pattern.allMatches(line, from)) {
      if (!free(m.start, m.end)) continue;
      final w = width(m);
      mark(m.start, m.end, kind);
      mark(m.start, m.start + w, SourceKind.markup);
      mark(m.end - w, m.end, SourceKind.markup);
    }
  }

  for (final m in _strongEmphasis.allMatches(line, from)) {
    if (!free(m.start, m.end)) continue;
    mark(m.start, m.end, SourceKind.strong);
    mark(m.start, m.end, SourceKind.emphasis);
    mark(m.start, m.start + 3, SourceKind.markup);
    mark(m.end - 3, m.end, SourceKind.markup);
    taken.add((m.start, m.end));
  }
  delimited(_strong, SourceKind.strong, (m) => 2);
  delimited(_emphasis, SourceKind.emphasis, (m) => 1);
  delimited(_strike, SourceKind.strike, (m) => 2);
}

class _Palette {
  final double fontSize;
  final Color muted;
  final Color accent;
  final Color math;
  final Color codeBackground;

  _Palette(
    this.fontSize,
    this.muted,
    this.accent,
    this.math,
    this.codeBackground,
  );

  factory _Palette.of(BuildContext context, TextStyle? style) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return _Palette(
      style?.fontSize ?? theme.textTheme.bodyLarge?.fontSize ?? 16,
      scheme.onSurfaceVariant.withValues(alpha: 0.7),
      scheme.primary,
      scheme.tertiary,
      scheme.surfaceContainerHighest,
    );
  }
}

const _headingScale = [1.5, 1.35, 1.2, 1.1, 1.05, 1.0];

/// [text] cut wherever a mark or the composing range starts or ends, each
/// piece styled by the marks over it.
List<InlineSpan> _spans(
  String text,
  List<SourceMark> marks,
  TextRange composing,
  _Palette palette,
) {
  // A line break takes the style of the line it ends. The field places the
  // caret before a break by the break's own box, which in a smaller font
  // sits back before the line's trailing spaces: `# ` above a line of text
  // put the caret after the `#`.
  marks = [
    for (final m in marks)
      if (m.end < text.length && text.codeUnitAt(m.end) == 0x0A)
        SourceMark(m.start, m.end + 1, m.kind, m.level)
      else
        m,
  ];
  final cuts = <int>{0, text.length};
  for (final m in marks) {
    cuts
      ..add(m.start)
      ..add(m.end);
  }
  if (composing.isValid && !composing.isCollapsed) {
    cuts
      ..add(composing.start)
      ..add(composing.end);
  }
  final points = cuts.where((c) => c >= 0 && c <= text.length).toList()..sort();
  final byStart = [...marks]..sort((a, b) => a.start.compareTo(b.start));

  final spans = <InlineSpan>[];
  final active = <SourceMark>[];
  var next = 0;
  for (var p = 0; p + 1 < points.length; p++) {
    final start = points[p];
    final end = points[p + 1];
    while (next < byStart.length && byStart[next].start <= start) {
      active.add(byStart[next++]);
    }
    active.removeWhere((m) => m.end <= start);
    final composingHere =
        composing.isValid && start >= composing.start && end <= composing.end;
    spans.add(
      TextSpan(
        text: text.substring(start, end),
        style: _style(active, composingHere, palette),
      ),
    );
  }
  return spans;
}

TextStyle? _style(List<SourceMark> active, bool composing, _Palette palette) {
  if (active.isEmpty && !composing) return null;
  FontWeight? weight;
  FontStyle? fontStyle;
  double? size;
  String? family;
  Color? color;
  Color? background;
  final decorations = <TextDecoration>[];
  var dimmed = false;
  for (final m in active) {
    switch (m.kind) {
      case SourceKind.heading:
        weight = FontWeight.w700;
        size = palette.fontSize * _headingScale[m.level - 1];
      case SourceKind.strong:
        weight = FontWeight.w700;
      case SourceKind.emphasis:
        fontStyle = FontStyle.italic;
      case SourceKind.strike:
        decorations.add(TextDecoration.lineThrough);
      case SourceKind.code:
        family = monoFont;
        background = palette.codeBackground;
      case SourceKind.codeBlock:
        family = monoFont;
      case SourceKind.math:
        color ??= palette.math;
      case SourceKind.link:
      case SourceKind.structure:
        color ??= palette.accent;
      case SourceKind.markup:
        dimmed = true;
    }
  }
  if (composing) decorations.add(TextDecoration.underline);
  return TextStyle(
    fontWeight: weight,
    fontStyle: fontStyle,
    fontSize: size,
    fontFamily: family,
    color: dimmed ? palette.muted : color,
    backgroundColor: background,
    decoration: decorations.isEmpty
        ? null
        : TextDecoration.combine(decorations),
  );
}

/// Wraps the text field editing a note's source, in [child]: paints code
/// block backgrounds across its full width, as a span's background covers
/// only the glyphs, and makes Tab and Shift+Tab indent list items. Give the
/// field [ListContinuation] too, so Enter continues lists.
class NoteSourceField extends StatefulWidget {
  final NoteSourceController controller;
  final Widget child;

  const NoteSourceField({
    super.key,
    required this.controller,
    required this.child,
  });

  @override
  State<NoteSourceField> createState() => _NoteSourceFieldState();
}

class _NoteSourceFieldState extends State<NoteSourceField> {
  final _paintKey = GlobalKey();
  final _scrolled = ValueNotifier(0);

  @override
  void dispose() {
    _scrolled.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return NotificationListener<ScrollNotification>(
      onNotification: (_) {
        _scrolled.value++;
        return false;
      },
      child: CustomPaint(
        key: _paintKey,
        painter: _BlockPainter(
          widget.controller,
          _paintKey,
          Theme.of(context).colorScheme.surfaceContainerHighest,
          Listenable.merge([widget.controller, _scrolled]),
        ),
        child: Shortcuts(
          shortcuts: const {
            SingleActivator(LogicalKeyboardKey.tab): _IndentIntent(
              deeper: true,
            ),
            SingleActivator(LogicalKeyboardKey.tab, shift: true): _IndentIntent(
              deeper: false,
            ),
          },
          child: Actions(
            actions: {_IndentIntent: _IndentAction(widget.controller)},
            child: widget.child,
          ),
        ),
      ),
    );
  }
}

class _BlockPainter extends CustomPainter {
  final NoteSourceController controller;
  final GlobalKey paintKey;
  final Color color;

  _BlockPainter(this.controller, this.paintKey, this.color, Listenable repaint)
    : super(repaint: repaint);

  /// How far a block reaches past the text on either side.
  static const _overhang = 6.0;

  @override
  void paint(Canvas canvas, Size size) {
    final box = paintKey.currentContext?.findRenderObject();
    if (box is! RenderBox) return;
    final editable = _editableIn(box);
    if (editable == null || !editable.hasSize) return;
    final blocks = controller.marks.where(
      (m) => m.kind == SourceKind.codeBlock,
    );
    if (blocks.isEmpty) return;
    final origin = editable.localToGlobal(Offset.zero, ancestor: box);
    final visible = origin & editable.size;
    canvas.save();
    canvas.clipRect(
      Rect.fromLTRB(
        visible.left - _overhang,
        visible.top,
        visible.right + _overhang,
        visible.bottom,
      ),
    );
    final paint = Paint()..color = color;
    for (final block in blocks) {
      final boxes = editable.getBoxesForSelection(
        TextSelection(baseOffset: block.start, extentOffset: block.end),
      );
      if (boxes.isEmpty) continue;
      var top = boxes.first.top;
      var bottom = boxes.first.bottom;
      for (final b in boxes) {
        if (b.top < top) top = b.top;
        if (b.bottom > bottom) bottom = b.bottom;
      }
      canvas.drawRRect(
        RRect.fromLTRBR(
          visible.left - _overhang,
          origin.dy + top,
          visible.right + _overhang,
          origin.dy + bottom,
          Corners.control.topLeft,
        ),
        paint,
      );
    }
    canvas.restore();
  }

  static RenderEditable? _editableIn(RenderObject root) {
    RenderEditable? found;
    void visit(RenderObject child) {
      if (found != null) return;
      if (child is RenderEditable) {
        found = child;
      } else {
        child.visitChildren(visit);
      }
    }

    root.visitChildren(visit);
    return found;
  }

  @override
  bool shouldRepaint(_BlockPainter old) =>
      old.controller != controller || old.color != color;
}

/// A list item's start: quote markers and indentation, the bullet or
/// number, the space after it and a task box.
final _itemPrefix = RegExp(
  r'^([ \t]*(?:>[ \t]?)*[ \t]*)(?:([-*+])|(\d{1,9})([.)]))([ \t]+)(\[[ xX]\][ \t]+)?',
);
final _quotePrefix = RegExp(r'^[ \t]*(?:>[ \t]?)+');

/// Continues a list or quote when Enter is pressed in one: the new line
/// starts with the next bullet, number or `>`. Enter in an empty item ends
/// the list instead, as in most editors. Not inside code blocks.
class ListContinuation extends TextInputFormatter {
  const ListContinuation();

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue old,
    TextEditingValue value,
  ) {
    final selection = old.selection;
    if (!selection.isValid ||
        !selection.isCollapsed ||
        (old.composing.isValid && !old.composing.isCollapsed)) {
      return value;
    }
    final caret = selection.start;
    final text = old.text;
    // Only a single line break typed at the caret.
    if (value.text.length != text.length + 1 ||
        value.text != '${text.substring(0, caret)}\n${text.substring(caret)}') {
      return value;
    }
    final lineStart = caret == 0 ? 0 : text.lastIndexOf('\n', caret - 1) + 1;
    var lineEnd = text.indexOf('\n', caret);
    if (lineEnd < 0) lineEnd = text.length;
    final line = text.substring(lineStart, lineEnd);

    String? next;
    int prefixLength;
    final item = _itemPrefix.firstMatch(line);
    if (item != null) {
      prefixLength = item.end;
      final number = item[3];
      next =
          item[1]! +
          (number == null ? item[2]! : '${int.parse(number) + 1}${item[4]}') +
          item[5]! +
          (item[6] == null ? '' : '[ ] ');
    } else {
      final quote = _quotePrefix.firstMatch(line);
      if (quote == null) return value;
      prefixLength = quote.end;
      next = quote[0]!;
    }
    // A break inside the marker itself stays a plain break.
    if (caret < lineStart + prefixLength) return value;
    final inCode = scanNoteSource(text).any(
      (m) =>
          m.kind == SourceKind.codeBlock && m.start <= caret && caret <= m.end,
    );
    if (inCode) return value;

    if (line.substring(prefixLength).trim().isEmpty) {
      // An empty item: drop its marker and end the list there.
      final keep = item == null ? '' : _quotePrefix.stringMatch(item[1]!) ?? '';
      return TextEditingValue(
        text: text.replaceRange(lineStart, lineEnd, keep),
        selection: TextSelection.collapsed(offset: lineStart + keep.length),
      );
    }
    final inserted = '\n$next';
    return TextEditingValue(
      text: text.replaceRange(caret, caret, inserted),
      selection: TextSelection.collapsed(offset: caret + inserted.length),
    );
  }
}

/// Bullets other apps copy, with the space or tab after them.
final _pastedBullet = RegExp(
  r'^([ \t]*)[•·⋅∙◦▪▫■□●○‣⁃–][ \t\u00a0]+',
  multiLine: true,
);

/// Rows of tab-separated cells, as spreadsheets copy them, as a markdown
/// table. Null if [text] isn't at least two rows of as many cells.
String? _pastedTable(String text) {
  final rows = [
    for (final line in text.replaceFirst(RegExp(r'[\r\n]+$'), '').split('\n'))
      line.replaceFirst(RegExp(r'\r$'), '').split('\t'),
  ];
  final columns = rows.first.length;
  if (rows.length < 2 ||
      columns < 2 ||
      rows.any((row) => row.length != columns) ||
      // Indented text rather than cells.
      rows.every((row) => row.first.trim().isEmpty)) {
    return null;
  }
  String line(Iterable<String> cells) => '| ${cells.join(' | ')} |';
  final lines = [
    for (final row in rows)
      line(row.map((cell) => cell.trim().replaceAll('|', r'\|'))),
  ];
  lines.insert(1, line(List.filled(columns, '---')));
  return '${lines.join('\n')}\n';
}

/// Makes pasted text markdown: the bullets of a list become `- `, keeping its
/// indentation, and spreadsheet cells pasted on an empty line a table.
class PasteAsMarkdown extends TextInputFormatter {
  const PasteAsMarkdown();

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue old,
    TextEditingValue value,
  ) {
    final selection = old.selection;
    if (!selection.isValid || value.composing.isValid) return value;
    final start = selection.start;
    final after = old.text.length - selection.end;
    final end = value.text.length - after;
    // More than a typed character, put where the selection was.
    if (end - start < 2 ||
        !value.selection.isCollapsed ||
        value.selection.end != end ||
        !value.text.startsWith(old.text.substring(0, start)) ||
        !value.text.endsWith(old.text.substring(selection.end))) {
      return value;
    }
    final pasted = value.text.substring(start, end);
    final lineStart = start == 0
        ? 0
        : old.text.lastIndexOf('\n', start - 1) + 1;
    final midLine = old.text.substring(lineStart, start).trim().isNotEmpty;
    final emptyLine =
        !midLine &&
        old.text
            .substring(selection.end, _lineEndAt(old.text, selection.end))
            .trim()
            .isEmpty;
    var table = emptyLine ? _pastedTable(pasted) : null;
    // Right below a paragraph it would be part of it.
    if (table != null &&
        lineStart > 0 &&
        !RegExp(r'(^|\n)[ \t]*\n$')
            .hasMatch(old.text.substring(0, lineStart))) {
      table = '\n$table';
    }
    final cleaned =
        table ??
        pasted.replaceAllMapped(
          _pastedBullet,
          (m) => midLine && m.start == 0 ? m[0]! : '${m[1]}- ',
        );
    if (cleaned == pasted) return value;
    final inCode = scanNoteSource(old.text).any(
      (m) =>
          m.kind == SourceKind.codeBlock && m.start <= start && start <= m.end,
    );
    if (inCode) return value;
    return TextEditingValue(
      text: value.text.replaceRange(start, end, cleaned),
      selection: TextSelection.collapsed(offset: start + cleaned.length),
    );
  }
}

/// [value] with every list item in its selection indented one level, or
/// outdented for [deeper] false. Null if the selection has no list item, so
/// Tab keeps its usual meaning there.
TextEditingValue? indentListItems(
  TextEditingValue value, {
  required bool deeper,
}) {
  final selection = value.selection;
  if (!selection.isValid) return null;
  final text = value.text;
  final first = selection.start == 0
      ? 0
      : text.lastIndexOf('\n', selection.start - 1) + 1;
  final edits = <(int, int, String)>[]; // offset, removed, inserted
  var lineStart = first;
  while (true) {
    var lineEnd = text.indexOf('\n', lineStart);
    if (lineEnd < 0) lineEnd = text.length;
    final item = _itemPrefix.firstMatch(text.substring(lineStart, lineEnd));
    if (item != null) {
      // Deep enough to nest under an item of the same kind above.
      final unit = item[3] == null ? 2 : item[3]!.length + 2;
      final at = lineStart + (_quotePrefix.stringMatch(item[1]!) ?? '').length;
      if (deeper) {
        edits.add((at, 0, ' ' * unit));
      } else {
        var spaces = 0;
        while (spaces < unit &&
            at + spaces < lineEnd &&
            text[at + spaces] == ' ') {
          spaces++;
        }
        if (spaces > 0) edits.add((at, spaces, ''));
      }
    }
    if (lineEnd >= selection.end || lineEnd >= text.length) break;
    lineStart = lineEnd + 1;
  }
  if (edits.isEmpty) {
    final anyItem = _itemPrefix.hasMatch(
      text.substring(first, _lineEndAt(text, selection.end)),
    );
    return anyItem ? value : null;
  }
  var result = text;
  var base = selection.baseOffset;
  var extent = selection.extentOffset;
  int shift(int offset, int at, int removed, int added) {
    if (offset <= at) return offset;
    if (offset < at + removed) return at;
    return offset - removed + added;
  }

  for (final (at, removed, inserted) in edits.reversed) {
    result = result.replaceRange(at, at + removed, inserted);
    base = shift(base, at, removed, inserted.length);
    extent = shift(extent, at, removed, inserted.length);
  }
  return TextEditingValue(
    text: result,
    selection: TextSelection(baseOffset: base, extentOffset: extent),
  );
}

int _lineEndAt(String text, int offset) {
  final end = text.indexOf('\n', offset);
  return end < 0 ? text.length : end;
}

class _IndentIntent extends Intent {
  final bool deeper;

  const _IndentIntent({required this.deeper});
}

class _IndentAction extends Action<_IndentIntent> {
  final TextEditingController controller;

  _IndentAction(this.controller);

  // Disabled outside lists, so Tab moves the focus there as usual.
  @override
  bool isEnabled(_IndentIntent intent) =>
      indentListItems(controller.value, deeper: intent.deeper) != null;

  @override
  Object? invoke(_IndentIntent intent) {
    final indented = indentListItems(controller.value, deeper: intent.deeper);
    if (indented != null) controller.value = indented;
    return null;
  }
}
