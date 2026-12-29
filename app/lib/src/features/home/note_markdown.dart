// Markdown with math, rendered from the `markdown` AST into plain text
// widgets, so one SelectionArea selects across blocks. Math is LaTeX or Typst,
// decided per note; formulas that don't parse fall back to their source.
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import '../../core/theme.dart';
import '../../core/ui/actions.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/fonts.dart';
import 'math_formula.dart';
import 'math_selection.dart';
import 'note_syntax.dart';
import 'note_table.dart';

/// A note in a box. [compact] is the card preview: no selection or links, and
/// images aren't fetched so the grid makes no network requests.
class NoteMarkdown extends StatelessWidget {
  final String data;
  final bool compact;

  const NoteMarkdown({super.key, required this.data, this.compact = false});

  @override
  Widget build(BuildContext context) {
    final nodes = parseNote(data);
    final builder = _Builder(
      _Styles.of(Theme.of(context), compact: compact),
      typst: usesTypstMath(nodes),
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
    final nodes = parseNote(data);
    final builder = _Builder(
      _Styles.of(Theme.of(context), compact: false),
      typst: usesTypstMath(nodes),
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
      codeBackground: compact ? scheme.inset : scheme.surfaceContainerHighest,
      border: scheme.outlineVariant,
    );
  }
}

const _blockTags = {
  'p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'blockquote', 'ul', 'ol', 'li', //
  'pre', 'hr', 'table', 'section', 'div', blockMathTag,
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
      case blockMathTag:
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
        borderRadius: Corners.control,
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
      child: NaturalTable(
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
  String? _latex(String formula) => typst ? typstLatex(formula) : formula;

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
        child: MathSelection(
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
        case inlineMathTag:
          final source = node.attributes['source']!;
          final latex = _latex(node.textContent);
          result.add(
            WidgetSpan(
              alignment: PlaceholderAlignment.baseline,
              baseline: TextBaseline.alphabetic,
              child: MathSelection(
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
