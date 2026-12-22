// Markdown with math, rendered from the `markdown` AST into plain text
// widgets, so one SelectionArea selects across blocks. `$` follows Pandoc's
// strict rules so "$5 and $10" stays text. Math is LaTeX or Typst, decided per
// note; formulas that don't parse fall back to their source.
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import '../../core/ui/actions.dart';
import '../../core/ui/fonts.dart';
import '../../rust/api/math.dart' show typstMathToLatex;
import 'math_formula.dart';

const _inlineTag = 'math-inline';
const _blockTag = 'math-block';

List<md.Node> _parse(String data) => md.Document(
  extensionSet: md.ExtensionSet.gitHubFlavored,
  blockSyntaxes: [_MathBlockSyntax(), _TypstDisplaySyntax()],
  inlineSyntaxes: [_MathInlineSyntax()],
  encodeHtml: false,
).parse(data);

/// Typst math to LaTeX for copying, `null` if it doesn't parse. The bridge in
/// the app; widget tests, which run without it, swap it.
@visibleForTesting
String? Function(String typst) typstToLatex = (typst) =>
    typstMathToLatex(typst: typst);

final _translations = <String, String?>{};

String? _latexFor(String typst) {
  if (_translations.length > 1000) _translations.clear();
  return _translations.putIfAbsent(typst, () => typstToLatex(typst));
}

/// A LaTeX command (`\frac`) or a braced attachment (`x_{12}`): Typst has
/// neither, so a note with either writes LaTeX.
final _latexMarker = RegExp(r'\\[A-Za-z]|[_^]\{');

/// Whether a note writes its math in Typst. Notes without LaTeX commands or
/// braced attachments do; the simple formulas both share render the same.
bool noteUsesTypstMath(String data) => _usesTypst(_parse(data));

bool _usesTypst(List<md.Node> nodes) {
  var math = false;
  var latex = false;
  void visit(md.Node node) {
    if (latex || node is! md.Element) return;
    if (node.tag == _inlineTag || node.tag == _blockTag) {
      math = true;
      if (node.attributes['typst'] != 'true' &&
          _latexMarker.hasMatch(node.textContent)) {
        latex = true;
      }
      return;
    }
    node.children?.forEach(visit);
  }

  nodes.forEach(visit);
  return math && !latex;
}

/// While set, formulas copy as LaTeX instead of as written.
var _copyAsLatex = false;

/// Runs [copy], a copy action of a selection, with formulas copied as LaTeX.
void copyMathAsLatex(VoidCallback copy) {
  _copyAsLatex = true;
  try {
    copy();
  } finally {
    _copyAsLatex = false;
  }
}

/// A note in a box. [compact] is the card preview: no selection or links, and
/// images aren't fetched so the grid makes no network requests.
class NoteMarkdown extends StatelessWidget {
  final String data;
  final bool compact;

  const NoteMarkdown({super.key, required this.data, this.compact = false});

  @override
  Widget build(BuildContext context) {
    final nodes = _parse(data);
    final builder = _Builder(
      _Styles.of(Theme.of(context), compact: compact),
      typst: _usesTypst(nodes),
      onLink: (link) => openLink(context, link.toString()),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      spacing: builder.styles.blockSpacing,
      children: builder.blocks(nodes),
    );
  }
}

/// Full-size [NoteMarkdown] as a sliver: top-level blocks are laid out only as
/// they scroll into view. Selectable when a [SelectionArea] is above it.
class NoteMarkdownSliver extends StatelessWidget {
  final String data;

  const NoteMarkdownSliver({super.key, required this.data});

  @override
  Widget build(BuildContext context) {
    final nodes = _parse(data);
    final builder = _Builder(
      _Styles.of(Theme.of(context), compact: false),
      typst: _usesTypst(nodes),
      onLink: (link) => openLink(context, link.toString()),
    );
    return SliverList.builder(
      itemCount: nodes.length,
      itemBuilder: (context, i) {
        final block = builder.block(nodes[i]);
        if (block == null) return const SizedBox.shrink();
        return Padding(
          padding: EdgeInsets.only(
            top: i == 0 ? 0 : builder.styles.blockSpacing,
          ),
          child: block,
        );
      },
    );
  }
}

class _Styles {
  final bool compact;
  final TextStyle body;
  final List<TextStyle> headings;
  final TextStyle code;
  final double blockSpacing;
  final Color link;
  final Color muted;
  final Color codeBackground;
  final Color border;

  const _Styles({
    required this.compact,
    required this.body,
    required this.headings,
    required this.code,
    required this.blockSpacing,
    required this.link,
    required this.muted,
    required this.codeBackground,
    required this.border,
  });

  factory _Styles.of(ThemeData theme, {required bool compact}) {
    final text = theme.textTheme;
    final scheme = theme.colorScheme;
    final body = (text.bodyMedium ?? const TextStyle()).copyWith(
      color: scheme.onSurface,
      fontSize: compact ? 13 : null,
    );
    TextStyle heading(TextStyle? style, double compactSize) => compact
        ? body.copyWith(
            fontSize: compactSize,
            fontWeight: FontWeight.w600,
            height: 1.2,
          )
        : (style ?? body).copyWith(color: scheme.onSurface);
    return _Styles(
      compact: compact,
      body: body,
      headings: [
        heading(text.headlineSmall, 17),
        heading(text.titleLarge, 16),
        heading(text.titleMedium, 15),
        heading(text.bodyLarge, 14),
        heading(text.bodyLarge, 13),
        heading(text.bodyLarge, 13),
      ],
      code: body.copyWith(
        fontFamily: monoFont,
        fontSize: compact ? 12 : (body.fontSize ?? 14) * 0.9,
      ),
      blockSpacing: compact ? 4 : 8,
      link: scheme.primary,
      muted: scheme.onSurfaceVariant,
      codeBackground: scheme.surfaceContainerHighest,
      border: scheme.outlineVariant,
    );
  }
}

const _blockTags = {
  'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'blockquote', 'ul', 'ol', 'li', //
  'pre', 'hr', 'table', 'section', 'div', _blockTag,
};

bool _isBlock(md.Node node) =>
    node is md.Element && _blockTags.contains(node.tag);

class _Builder {
  final _Styles styles;

  /// The note writes its math in Typst.
  final bool typst;

  /// Opens a tapped link.
  final void Function(Uri link) onLink;

  _Builder(this.styles, {required this.typst, required this.onLink});

  bool get _selectable => !styles.compact;

  List<Widget> blocks(List<md.Node> nodes) => [
    for (final node in nodes) ?block(node),
  ];

  Widget? block(md.Node node) {
    if (node is md.Text) {
      final text = node.text.trim();
      return text.isEmpty ? null : _leaf(_text([md.Text(text)], styles.body));
    }
    if (node is! md.Element) return null;
    final children = node.children ?? const <md.Node>[];
    switch (node.tag) {
      case 'h1' || 'h2' || 'h3' || 'h4' || 'h5' || 'h6':
        final level = int.parse(node.tag.substring(1));
        return _leaf(_text(children, styles.headings[level - 1]));
      case 'p':
        return _leaf(_text(children, styles.body));
      case 'blockquote':
        return Container(
          padding: const EdgeInsets.only(left: 12),
          decoration: BoxDecoration(
            border: Border(left: BorderSide(color: styles.border, width: 3)),
          ),
          child: DefaultTextStyle.merge(
            style: TextStyle(color: styles.muted),
            child: _column(_mixed(children)),
          ),
        );
      case 'ul' || 'ol':
        return _list(node);
      case 'pre':
        return _codeBlock(node.textContent);
      case 'hr':
        return Divider(height: styles.compact ? 8 : 16, color: styles.border);
      case 'table':
        return _table(node);
      case _blockTag:
        // `$ x $` on its own is Typst display math; in a LaTeX note it's text.
        if (node.attributes['typst'] == 'true' && !typst) {
          return _leaf(
            _text([md.Text(node.attributes['source']!)], styles.body),
          );
        }
        return _leaf(_blockMath(node));
      default:
        return children.any(_isBlock)
            ? _column(_mixed(children))
            : _leaf(_text(children, styles.body));
    }
  }

  Widget _column(List<Widget> children) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    mainAxisSize: MainAxisSize.min,
    spacing: styles.blockSpacing,
    children: children,
  );

  /// Blocks, with runs of inline nodes between them as paragraphs, as in a
  /// tight list item that holds a nested list.
  List<Widget> _mixed(List<md.Node> nodes) {
    final result = <Widget>[];
    var inline = <md.Node>[];
    void flush() {
      if (inline.any((n) => n is! md.Text || n.text.trim().isNotEmpty)) {
        result.add(_leaf(_text(inline, styles.body)));
      }
      inline = [];
    }

    for (final node in nodes) {
      if (_isBlock(node)) {
        flush();
        if (block(node) case final widget?) result.add(widget);
      } else {
        inline.add(node);
      }
    }
    flush();
    return result;
  }

  /// A unit that copies as its own line: text in one leaf is joined, leaves
  /// are joined with line breaks.
  Widget _leaf(Widget child) =>
      _selectable ? _LeafSelection(child: child) : child;

  Widget _text(List<md.Node> nodes, TextStyle style) =>
      _InlineText(nodes: nodes, style: style, builder: this);

  Widget _list(md.Element list) {
    final ordered = list.tag == 'ol';
    var number = int.tryParse(list.attributes['start'] ?? '') ?? 1;
    final items = [
      for (final item in list.children ?? const <md.Node>[])
        if (item is md.Element && item.tag == 'li') item,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      spacing: styles.compact ? 2 : 4,
      children: [
        for (final item in items)
          _listItem(item, ordered ? '${number++}.' : '•'),
      ],
    );
  }

  Widget _listItem(md.Element item, String marker) {
    var children = item.children ?? const <md.Node>[];
    bool? checked;
    if (children.firstOrNull case md.Element(tag: 'input') && final box) {
      checked = box.attributes.containsKey('checked');
      children = children.skip(1).toList();
    }
    // `1.  Bird` leaves the extra space on the text; the marker spaces it.
    children = _trimStart(children);
    final markerWidget = checked == null
        ? Text('$marker ', style: styles.body.copyWith(color: styles.muted))
        : Icon(
            checked ? Icons.check_box_outlined : Icons.check_box_outline_blank,
            size: (styles.body.fontSize ?? 14) * 1.2,
            color: styles.muted,
          );
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          width: styles.compact ? 16 : 24,
          child: Align(alignment: Alignment.topLeft, child: markerWidget),
        ),
        Expanded(child: _column(_mixed(children))),
      ],
    );
  }

  static List<md.Node> _trimStart(List<md.Node> nodes) {
    switch (nodes.firstOrNull) {
      case md.Text(:final text) when text.startsWith(RegExp(r'\s')):
        return [md.Text(text.trimLeft()), ...nodes.skip(1)];
      case md.Element(tag: 'p', :final children?) && final p:
        final trimmed = _trimStart(children);
        if (identical(trimmed, children)) return nodes;
        return [
          md.Element('p', trimmed)..attributes.addAll(p.attributes),
          ...nodes.skip(1),
        ];
      default:
        return nodes;
    }
  }

  Widget _codeBlock(String source) {
    final text = Text(
      source.endsWith('\n') ? source.substring(0, source.length - 1) : source,
      style: styles.code,
      softWrap: false,
      overflow: styles.compact ? TextOverflow.clip : null,
    );
    return Container(
      padding: EdgeInsets.all(styles.compact ? 4 : 8),
      decoration: BoxDecoration(
        color: styles.codeBackground,
        borderRadius: BorderRadius.circular(6),
      ),
      child: _leaf(
        styles.compact
            ? text
            : SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: text,
              ),
      ),
    );
  }

  Widget _table(md.Element table) {
    final rows = <List<Widget>>[];
    var headerRows = 0;
    for (final section in table.children ?? const <md.Node>[]) {
      if (section is! md.Element) continue;
      final header = section.tag == 'thead';
      for (final row in section.children ?? const <md.Node>[]) {
        if (row is! md.Element || row.tag != 'tr') continue;
        if (header) headerRows++;
        rows.add([
          for (final cell in row.children ?? const <md.Node>[])
            if (cell is md.Element)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                child: _leaf(
                  _InlineText(
                    nodes: cell.children ?? const [],
                    style: header
                        ? styles.body.copyWith(fontWeight: FontWeight.w600)
                        : styles.body,
                    builder: this,
                    align: switch (cell.attributes['align']) {
                      'center' => TextAlign.center,
                      'right' => TextAlign.right,
                      _ => TextAlign.left,
                    },
                  ),
                ),
              ),
        ]);
      }
    }
    if (rows.isEmpty) return const SizedBox.shrink();
    final columns = rows.map((r) => r.length).reduce(math.max);
    for (final row in rows) {
      while (row.length < columns) {
        row.add(const SizedBox.shrink());
      }
    }
    if (styles.compact) {
      return Table(
        border: TableBorder.all(color: styles.border),
        defaultColumnWidth: const FlexColumnWidth(),
        children: [
          for (final (i, row) in rows.indexed)
            TableRow(
              decoration: i < headerRows
                  ? BoxDecoration(color: styles.codeBackground)
                  : null,
              children: row,
            ),
        ],
      );
    }
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: _NaturalTable(
        columns: columns,
        headerRows: headerRows,
        border: styles.border,
        headerColor: styles.codeBackground,
        children: [for (final row in rows) ...row],
      ),
    );
  }

  /// The formula's LaTeX for copying, translated from Typst in a Typst note.
  /// `null` if it doesn't translate.
  String? _latex(String formula) => typst ? _latexFor(formula) : formula;

  /// A formula, or its [source] if it doesn't lay out.
  Widget _math(
    String formula, {
    required bool display,
    required TextStyle? style,
    required String source,
  }) {
    final layout = mathLayout(formula, latex: !typst, display: display);
    if (layout == null) return Text(source, style: style);
    return MathFormula(layout, style: style);
  }

  Widget _blockMath(md.Element element) {
    final source = element.attributes['source']!;
    final latex = _latex(element.textContent);
    final formula = _math(
      element.textContent,
      display: true,
      style: styles.body,
      source: source,
    );
    return Padding(
      padding: EdgeInsets.symmetric(vertical: styles.compact ? 2 : 6),
      child: Center(
        child: _MathSelection(
          source: source,
          latex: latex == null ? null : '\$\$$latex\$\$',
          child: styles.compact
              ? FittedBox(fit: BoxFit.scaleDown, child: formula)
              : SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: formula,
                ),
        ),
      ),
    );
  }

  List<InlineSpan> spans(
    List<md.Node> nodes,
    TextStyle style,
    List<TapGestureRecognizer> recognizers, {
    Uri? link,
  }) {
    TapGestureRecognizer? recognizer() {
      if (link == null || !_selectable) return null;
      final tap = TapGestureRecognizer()..onTap = () => onLink(link);
      recognizers.add(tap);
      return tap;
    }

    final result = <InlineSpan>[];
    for (final node in nodes) {
      if (node is md.Text) {
        result.add(
          TextSpan(
            text: node.text.replaceAll('\n', ' '),
            style: style,
            recognizer: recognizer(),
            mouseCursor: link != null && _selectable
                ? SystemMouseCursors.click
                : null,
          ),
        );
        continue;
      }
      if (node is! md.Element) continue;
      List<InlineSpan> inner(TextStyle s, {Uri? link2}) =>
          spans(node.children ?? const [], s, recognizers, link: link2 ?? link);
      switch (node.tag) {
        case 'strong':
          result.addAll(inner(style.copyWith(fontWeight: FontWeight.bold)));
        case 'em':
          result.addAll(inner(style.copyWith(fontStyle: FontStyle.italic)));
        case 'del':
          result.addAll(
            inner(style.copyWith(decoration: TextDecoration.lineThrough)),
          );
        case 'code':
          result.add(
            TextSpan(
              text: node.textContent,
              style: styles.code.copyWith(
                backgroundColor: styles.codeBackground,
                color: style.color,
              ),
            ),
          );
        case 'a':
          final href = Uri.tryParse(node.attributes['href'] ?? '');
          result.addAll(
            inner(
              style.copyWith(
                color: styles.link,
                decoration: TextDecoration.underline,
                decorationColor: styles.link,
              ),
              link2: href,
            ),
          );
        case 'br':
          result.add(const TextSpan(text: '\n'));
        case 'img':
          result.add(
            WidgetSpan(
              alignment: PlaceholderAlignment.middle,
              child: _image(node.attributes['src'], node.attributes['alt']),
            ),
          );
        case _inlineTag:
          final source = node.attributes['source']!;
          final latex = _latex(node.textContent);
          result.add(
            WidgetSpan(
              alignment: PlaceholderAlignment.baseline,
              baseline: TextBaseline.alphabetic,
              child: _MathSelection(
                source: source,
                latex: latex == null ? null : '\$$latex\$',
                child: _math(
                  node.textContent,
                  display: node.attributes['display'] == 'true',
                  style: style,
                  source: source,
                ),
              ),
            ),
          );
        default:
          result.addAll(inner(style));
      }
    }
    return result;
  }

  Widget _image(String? src, String? alt) {
    final uri = src == null ? null : Uri.tryParse(src);
    final web = uri != null && (uri.scheme == 'https' || uri.scheme == 'http');
    if (styles.compact || !web) return _imagePlaceholder(alt);
    return Image.network(
      src!,
      semanticLabel: alt,
      errorBuilder: (_, _, _) => _imagePlaceholder(alt),
    );
  }

  Widget _imagePlaceholder(String? alt) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(Icons.image_outlined, size: 14, color: styles.muted),
        if (alt != null && alt.isNotEmpty) ...[
          const SizedBox(width: 4),
          Flexible(
            child: Text(
              alt,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 12, color: styles.muted),
            ),
          ),
        ],
      ],
    );
  }
}

/// Inline nodes as one [Text.rich], owning its link recognizers.
class _InlineText extends StatefulWidget {
  final List<md.Node> nodes;
  final TextStyle style;
  final _Builder builder;
  final TextAlign align;

  const _InlineText({
    required this.nodes,
    required this.style,
    required this.builder,
    this.align = TextAlign.start,
  });

  @override
  State<_InlineText> createState() => _InlineTextState();
}

class _InlineTextState extends State<_InlineText> {
  final _recognizers = <TapGestureRecognizer>[];

  void _disposeRecognizers() {
    for (final r in _recognizers) {
      r.dispose();
    }
    _recognizers.clear();
  }

  @override
  void dispose() {
    _disposeRecognizers();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    _disposeRecognizers();
    return Text.rich(
      TextSpan(
        style: widget.style,
        children: widget.builder.spans(
          widget.nodes,
          widget.style,
          _recognizers,
        ),
      ),
      textAlign: widget.align,
    );
  }
}

/// Copies its text as one line: a line break follows when the selection runs
/// through its end. Flutter otherwise joins blocks without one.
class _LeafSelection extends StatefulWidget {
  final Widget child;

  const _LeafSelection({required this.child});

  @override
  State<_LeafSelection> createState() => _LeafSelectionState();
}

class _LeafSelectionState extends State<_LeafSelection> {
  final _delegate = _LineSelectionDelegate();

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      SelectionContainer(delegate: _delegate, child: widget.child);
}

class _LineSelectionDelegate extends StaticSelectionContainerDelegate {
  @override
  SelectedContent? getSelectedContent() {
    final content = super.getSelectedContent();
    if (content == null || selectables.isEmpty) return content;
    final last = selectables.last;
    final range = last.getSelection();
    final throughEnd =
        range != null &&
        math.max(range.startOffset, range.endOffset) >= last.contentLength;
    return throughEnd
        ? SelectedContent(plainText: '${content.plainText}\n')
        : content;
  }
}

/// A table whose columns are as wide as their widest cell, its [children] in
/// rows of [columns]. Each cell is laid out at its natural width, rather
/// than asked for intrinsic widths as [IntrinsicColumnWidth] does.
class _NaturalTable extends MultiChildRenderObjectWidget {
  final int columns;

  /// Leading rows drawn on [headerColor].
  final int headerRows;
  final Color border;
  final Color headerColor;

  const _NaturalTable({
    required this.columns,
    required this.headerRows,
    required this.border,
    required this.headerColor,
    required super.children,
  });

  @override
  _RenderNaturalTable createRenderObject(BuildContext context) =>
      _RenderNaturalTable(
        columns: columns,
        headerRows: headerRows,
        border: border,
        headerColor: headerColor,
      );

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderNaturalTable renderObject,
  ) {
    renderObject
      ..columns = columns
      ..headerRows = headerRows
      ..border = border
      ..headerColor = headerColor;
  }
}

class _NaturalTableParentData extends ContainerBoxParentData<RenderBox> {}

class _RenderNaturalTable extends RenderBox
    with
        ContainerRenderObjectMixin<RenderBox, _NaturalTableParentData>,
        RenderBoxContainerDefaultsMixin<RenderBox, _NaturalTableParentData> {
  _RenderNaturalTable({
    required this._columns,
    required this._headerRows,
    required this._border,
    required this._headerColor,
  });

  static const _line = 1.0;

  int _columns;
  set columns(int value) {
    if (value == _columns) return;
    _columns = value;
    markNeedsLayout();
  }

  int _headerRows;
  set headerRows(int value) {
    if (value == _headerRows) return;
    _headerRows = value;
    markNeedsPaint();
  }

  Color _border;
  set border(Color value) {
    if (value == _border) return;
    _border = value;
    markNeedsPaint();
  }

  Color _headerColor;
  set headerColor(Color value) {
    if (value == _headerColor) return;
    _headerColor = value;
    markNeedsPaint();
  }

  /// Where each column and row starts, after the line before it, then where
  /// the table ends.
  var _xs = <double>[];
  var _ys = <double>[];

  @override
  void setupParentData(RenderBox child) {
    if (child.parentData is! _NaturalTableParentData) {
      child.parentData = _NaturalTableParentData();
    }
  }

  @override
  void performLayout() {
    final cells = getChildrenAsList();
    final rows = (cells.length / _columns).ceil();
    final widths = List.filled(_columns, 0.0);
    for (final (i, cell) in cells.indexed) {
      cell.layout(const BoxConstraints(), parentUsesSize: true);
      final c = i % _columns;
      widths[c] = math.max(widths[c], cell.size.width);
    }
    final heights = List.filled(rows, 0.0);
    for (final (i, cell) in cells.indexed) {
      cell.layout(
        BoxConstraints.tightFor(width: widths[i % _columns]),
        parentUsesSize: true,
      );
      final r = i ~/ _columns;
      heights[r] = math.max(heights[r], cell.size.height);
    }
    List<double> starts(List<double> lengths) {
      final result = [_line];
      for (final length in lengths) {
        result.add(result.last + length + _line);
      }
      return result;
    }

    _xs = starts(widths);
    _ys = starts(heights);
    for (final (i, cell) in cells.indexed) {
      (cell.parentData! as _NaturalTableParentData).offset = Offset(
        _xs[i % _columns],
        _ys[i ~/ _columns],
      );
    }
    size = constraints.constrain(Size(_xs.last, _ys.last));
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    final canvas = context.canvas;
    final rows = _ys.length - 1;
    final headerRows = math.min(_headerRows, rows);
    if (headerRows > 0) {
      canvas.drawRect(
        Rect.fromLTRB(0, 0, _xs.last, _ys[headerRows]).shift(offset),
        Paint()..color = _headerColor,
      );
    }
    defaultPaint(context, offset);
    // A line runs just before each column and row, and before the end.
    final line = Paint()..color = _border;
    for (final x in _xs) {
      canvas.drawRect(
        Rect.fromLTWH(offset.dx + x - _line, offset.dy, _line, _ys.last),
        line,
      );
    }
    for (final y in _ys) {
      canvas.drawRect(
        Rect.fromLTWH(offset.dx, offset.dy + y - _line, _xs.last, _line),
        line,
      );
    }
  }

  @override
  bool hitTestChildren(BoxHitTestResult result, {required Offset position}) =>
      defaultHitTestChildren(result, position: position);
}

/// A formula that selects as a whole and copies as its source, or as [latex]
/// under [copyMathAsLatex].
class _MathSelection extends SingleChildRenderObjectWidget {
  final String source;
  final String? latex;

  _MathSelection({required this.source, this.latex, required Widget child})
    : super(child: SelectionContainer.disabled(child: child));

  @override
  _RenderMathSelection createRenderObject(BuildContext context) =>
      _RenderMathSelection(
        source: source,
        latex: latex,
        registrar: SelectionContainer.maybeOf(context),
        color: _selectionColor(context),
      );

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderMathSelection renderObject,
  ) {
    renderObject
      ..source = source
      ..latex = latex
      ..registrar = SelectionContainer.maybeOf(context)
      ..color = _selectionColor(context);
  }

  static Color _selectionColor(BuildContext context) =>
      DefaultSelectionStyle.of(context).selectionColor ??
      Theme.of(context).colorScheme.primary.withValues(alpha: 0.4);
}

class _RenderMathSelection extends RenderProxyBox
    with Selectable, SelectionRegistrant {
  _RenderMathSelection({
    required this.source,
    required this.latex,
    required SelectionRegistrar? registrar,
    required this._color,
  }) {
    this.registrar = registrar;
  }

  String source;
  String? latex;

  Color _color;
  set color(Color value) {
    if (value == _color) return;
    _color = value;
    markNeedsPaint();
  }

  Offset? _start;
  Offset? _end;
  LayerLink? _startHandle;
  LayerLink? _endHandle;
  final _listeners = <VoidCallback>[];
  SelectionGeometry _geometry = const SelectionGeometry(
    status: SelectionStatus.none,
    hasContent: true,
  );

  @override
  SelectionGeometry get value => _geometry;

  @override
  void addListener(VoidCallback listener) => _listeners.add(listener);

  @override
  void removeListener(VoidCallback listener) => _listeners.remove(listener);

  @override
  int get contentLength => source.length;

  @override
  List<Rect> get boundingBoxes => [Offset.zero & size];

  @override
  SelectedContent? getSelectedContent() => _geometry.hasSelection
      ? SelectedContent(
          plainText: _copyAsLatex && latex != null ? latex! : source,
        )
      : null;

  @override
  SelectedContentRange? getSelection() => _geometry.hasSelection
      ? SelectedContentRange(startOffset: 0, endOffset: source.length)
      : null;

  @override
  void pushHandleLayers(LayerLink? startHandle, LayerLink? endHandle) {
    if (_startHandle == startHandle && _endHandle == endHandle) return;
    _startHandle = startHandle;
    _endHandle = endHandle;
    // Flutter may clear the handles of a formula that was already removed.
    if (attached) markNeedsPaint();
  }

  @override
  SelectionResult dispatchSelectionEvent(SelectionEvent event) {
    final rect = Offset.zero & size;
    var result = SelectionResult.none;
    switch (event) {
      case SelectionEdgeUpdateEvent(:final globalPosition):
        final point = globalToLocal(globalPosition);
        final adjusted = SelectionUtils.adjustDragOffset(rect, point);
        if (event.type == SelectionEventType.startEdgeUpdate) {
          _start = adjusted;
        } else {
          _end = adjusted;
        }
        result = SelectionUtils.getResultBasedOnRect(rect, point);
      case ClearSelectionEvent():
        _start = _end = null;
      case SelectAllSelectionEvent():
        _start = Offset.zero;
        _end = rect.bottomRight;
      // A paragraph selected around an inline formula takes it in whole, then
      // moves on to the text after it.
      case SelectParagraphSelectionEvent(absorb: true):
        _start = Offset.zero;
        _end = rect.bottomRight;
        result = SelectionResult.next;
      // Flutter asks a formula for the word at a tap on it or, when nothing
      // is under the tap, the nearest one, and expects a selection either way.
      case SelectWordSelectionEvent() || SelectParagraphSelectionEvent():
        _start = Offset.zero;
        _end = rect.bottomRight;
        result = SelectionResult.end;
      case GranularlyExtendSelectionEvent(:final forward, :final isEnd):
        result = _extend(forward: forward, isEnd: isEnd, rect: rect);
      case DirectionallyExtendSelectionEvent(:final direction, :final isEnd):
        final forward =
            direction == SelectionExtendDirection.forward ||
            direction == SelectionExtendDirection.nextLine;
        result = _extend(forward: forward, isEnd: isEnd, rect: rect);
      default:
        break;
    }
    _updateGeometry();
    return result;
  }

  SelectionResult _extend({
    required bool forward,
    required bool isEnd,
    required Rect rect,
  }) {
    if (_start == null || _end == null) {
      _start = _end = forward ? Offset.zero : rect.bottomRight;
    }
    final target = forward ? rect.bottomRight : Offset.zero;
    final current = isEnd ? _end : _start;
    if (isEnd) {
      _end = target;
    } else {
      _start = target;
    }
    if (current == target) {
      return forward ? SelectionResult.next : SelectionResult.previous;
    }
    return SelectionResult.end;
  }

  void _updateGeometry() {
    final rect = Offset.zero & size;
    final selected =
        _start != null &&
        _end != null &&
        !Rect.fromPoints(_start!, _end!).intersect(rect).isEmpty;
    final next = selected
        ? SelectionGeometry(
            status: SelectionStatus.uncollapsed,
            hasContent: true,
            startSelectionPoint: SelectionPoint(
              localPosition: rect.bottomLeft,
              lineHeight: size.height,
              handleType: TextSelectionHandleType.left,
            ),
            endSelectionPoint: SelectionPoint(
              localPosition: rect.bottomRight,
              lineHeight: size.height,
              handleType: TextSelectionHandleType.right,
            ),
            selectionRects: [rect],
          )
        : const SelectionGeometry(
            status: SelectionStatus.none,
            hasContent: true,
          );
    if (next == _geometry) return;
    _geometry = next;
    for (final listener in List.of(_listeners)) {
      listener();
    }
    if (attached) markNeedsPaint();
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    super.paint(context, offset);
    if (!_geometry.hasSelection) return;
    context.canvas.drawRect(offset & size, Paint()..color = _color);
    if (_startHandle case final link?) {
      context.pushLayer(
        LeaderLayer(
          link: link,
          offset: offset + _geometry.startSelectionPoint!.localPosition,
        ),
        (context, offset) {},
        Offset.zero,
      );
    }
    if (_endHandle case final link?) {
      context.pushLayer(
        LeaderLayer(
          link: link,
          offset: offset + _geometry.endSelectionPoint!.localPosition,
        ),
        (context, offset) {},
        Offset.zero,
      );
    }
  }

  @override
  void dispose() {
    _listeners.clear();
    super.dispose();
  }
}

/// `$$…$$` and `\[…\]` mid-paragraph render in display style but stay inline.
class _MathInlineSyntax extends md.InlineSyntax {
  _MathInlineSyntax()
    : super(
        r'\$\$([^\n]+?)\$\$' // 1: $$…$$
        r'|\\\[([^\n]+?)\\\]' // 2: \[…\]
        r'|\\\(([^\n]+?)\\\)' // 3: \(…\)
        // 4: $…$ with no space inside the delimiters and no digit after the closer.
        r'|\$(?![\s$])((?:\\.|[^\\\n$])*?[^\s\\$])\$(?!\d)',
      );

  @override
  bool onMatch(md.InlineParser parser, Match match) {
    final display = match[1] != null || match[2] != null;
    final tex = match[1] ?? match[2] ?? match[3] ?? match[4]!;
    parser.addNode(
      md.Element.text(_inlineTag, tex)
        ..attributes['display'] = '$display'
        ..attributes['source'] = match[0]!,
    );
    return true;
  }
}

/// Display math on its own line(s). An unclosed `$$` stays a paragraph.
class _MathBlockSyntax extends md.BlockSyntax {
  static final _open = RegExp(r'^ {0,3}(\$\$|\\\[)(.*)$');

  @override
  RegExp get pattern => _open;

  @override
  bool canParse(md.BlockParser parser) => _lineCount(parser) != null;

  /// Null if the current line doesn't open a closed math block.
  int? _lineCount(md.BlockParser parser) {
    final match = _open.firstMatch(parser.current.content);
    if (match == null) return null;
    final close = match[1] == r'$$' ? r'$$' : r'\]';
    final rest = match[2]!.trimRight();
    if (rest.length > close.length && rest.endsWith(close)) {
      return rest.substring(0, rest.length - close.length).trim().isEmpty
          ? null
          : 1;
    }
    for (var ahead = 1; ; ahead++) {
      final line = parser.peek(ahead);
      if (line == null) return null;
      if (line.content.trimRight().endsWith(close)) return ahead + 1;
    }
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    final count = _lineCount(parser)!;
    final close = _open.firstMatch(parser.current.content)![1] == r'$$'
        ? r'$$'
        : r'\]';
    final lines = <String>[];
    for (var i = 0; i < count; i++) {
      lines.add(parser.current.content);
      parser.advance();
    }
    final source = lines.join('\n');
    var tex = source.trim();
    tex = tex.substring(2, tex.length - close.length).trim();
    return md.Element.text(_blockTag, tex)..attributes['source'] = source;
  }
}

/// Typst display math: a paragraph that opens with `$` and a space or line
/// end and closes with ` $`, as in `$ x^2 $`. Prices like "$ 12 or $ 15"
/// don't close that way.
class _TypstDisplaySyntax extends md.BlockSyntax {
  static final _open = RegExp(r'^ {0,3}\$(\s|$)');

  @override
  RegExp get pattern => _open;

  @override
  bool canParse(md.BlockParser parser) => _lineCount(parser) != null;

  int? _lineCount(md.BlockParser parser) {
    if (!_open.hasMatch(parser.current.content)) return null;
    for (var ahead = 0; ; ahead++) {
      final line = ahead == 0 ? parser.current : parser.peek(ahead);
      if (line == null || line.content.trim().isEmpty) return null;
      final text = line.content.trimRight();
      final closes = RegExp(r'\s\$$').hasMatch(text) && text.trim() != r'$';
      if (closes || (ahead > 0 && text.trim() == r'$')) {
        return ahead + 1;
      }
    }
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    final count = _lineCount(parser)!;
    final lines = <String>[];
    for (var i = 0; i < count; i++) {
      lines.add(parser.current.content);
      parser.advance();
    }
    final source = lines.join('\n');
    final trimmed = source.trim();
    final body = trimmed.substring(1, trimmed.length - 1).trim();
    if (body.isEmpty) return md.Element.text('p', source);
    return md.Element.text(_blockTag, body)
      ..attributes['source'] = source
      ..attributes['typst'] = 'true';
  }
}
