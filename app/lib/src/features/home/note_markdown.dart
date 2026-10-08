// Markdown rendering for text notes, shared by the item viewer and the
// grid card's preview — plus TeX math: `$…$` / `\(…\)` inline, `$$…$$` /
// `\[…\]` as display math (a block of its own when it stands on its own
// line(s), inline in display style otherwise). Rendered natively by
// flutter_math_fork, so it reflows with the text and needs no WebView.
//
// Notes are stored as plain `text/plain` and anything can be pasted in, so
// the `$` rules are deliberately strict (Pandoc's): an opening `$` must be
// followed by a non-space, a closing `$` preceded by one and not followed
// by a digit — "$5 and $10" stays text. `\$` is a literal dollar. And
// whatever does match but isn't valid TeX falls back to its original
// source text, so a false positive costs nothing.
import 'package:flutter/material.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:flutter_math_fork/flutter_math.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:url_launcher/url_launcher.dart';

const _inlineTag = 'math-inline';
const _blockTag = 'math-block';

class NoteMarkdown extends StatelessWidget {
  final String data;

  /// Card-sized preview: smaller type, no selection, no tappable links (a
  /// tap anywhere belongs to the card), and images shown as their alt text
  /// instead of being fetched — the grid shouldn't make network requests
  /// on its own (same reasoning as link previews being opt-in).
  final bool compact;

  const NoteMarkdown({super.key, required this.data, this.compact = false});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final sheet = compact ? _compactStyleSheet(theme) : MarkdownStyleSheet.fromTheme(theme);
    return MarkdownBody(
      data: data,
      selectable: !compact,
      styleSheet: sheet,
      blockSyntaxes: [_MathBlockSyntax()],
      inlineSyntaxes: [_MathInlineSyntax()],
      builders: {
        _inlineTag: _InlineMathBuilder(),
        _blockTag: _BlockMathBuilder(style: sheet.p, scrollable: !compact),
      },
      imageBuilder: compact ? (uri, title, alt) => _imagePlaceholder(theme, alt) : null,
      onTapLink: compact
          ? null
          : (text, href, title) {
              final uri = href == null ? null : Uri.tryParse(href);
              if (uri != null) launchUrl(uri, mode: LaunchMode.externalApplication);
            },
    );
  }

  /// Same as the card's previous plain-text preview (13 pt body), with
  /// headings scaled down to stay proportionate at that size.
  static MarkdownStyleSheet _compactStyleSheet(ThemeData theme) {
    final base = MarkdownStyleSheet.fromTheme(theme);
    TextStyle? heading(TextStyle? style, double size) =>
        style?.copyWith(fontSize: size, fontWeight: FontWeight.w600, height: 1.2);
    return base.copyWith(
      p: base.p?.copyWith(fontSize: 13),
      h1: heading(base.h1, 17),
      h2: heading(base.h2, 16),
      h3: heading(base.h3, 15),
      h4: heading(base.h4, 14),
      h5: heading(base.h5, 13),
      h6: heading(base.h6, 13),
      code: base.code?.copyWith(fontSize: 12),
      listBullet: base.listBullet?.copyWith(fontSize: 13),
      blockSpacing: 4,
      h1Padding: EdgeInsets.zero,
      h2Padding: EdgeInsets.zero,
      h3Padding: EdgeInsets.zero,
    );
  }

  static Widget _imagePlaceholder(ThemeData theme, String? alt) {
    final color = theme.colorScheme.onSurfaceVariant;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(Icons.image_outlined, size: 14, color: color),
        if (alt != null && alt.isNotEmpty) ...[
          const SizedBox(width: 4),
          Flexible(
            child: Text(alt, maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(fontSize: 12, color: color)),
          ),
        ],
      ],
    );
  }
}

/// Inline math. `$$…$$` and `\[…\]` mid-paragraph render in display style
/// but stay inline; on a line of their own `_MathBlockSyntax` takes them.
class _MathInlineSyntax extends md.InlineSyntax {
  _MathInlineSyntax()
    : super(
        r'\$\$([^\n]+?)\$\$' // 1: $$…$$
        r'|\\\[([^\n]+?)\\\]' // 2: \[…\]
        r'|\\\(([^\n]+?)\\\)' // 3: \(…\)
        // 4: $…$ — non-space right after the opener and right before the
        // closer, no digit right after the closer, `\$` allowed inside.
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

/// Display math standing on its own line(s): `$$ … $$` or `\[ … \]`, either
/// on one line or with the delimiters on lines of their own. Only taken
/// when the closing delimiter actually exists — an unclosed `$$` stays an
/// ordinary paragraph.
class _MathBlockSyntax extends md.BlockSyntax {
  static final _open = RegExp(r'^ {0,3}(\$\$|\\\[)(.*)$');

  @override
  RegExp get pattern => _open;

  @override
  bool canParse(md.BlockParser parser) => _lineCount(parser) != null;

  /// How many lines, from the current one, the block spans — or `null` if
  /// the current line doesn't open a closed math block.
  int? _lineCount(md.BlockParser parser) {
    final match = _open.firstMatch(parser.current.content);
    if (match == null) return null;
    final close = match[1] == r'$$' ? r'$$' : r'\]';
    final rest = match[2]!.trimRight();
    // One-liner: the opener's own line also ends with the closer.
    if (rest.length > close.length && rest.endsWith(close)) {
      return rest.substring(0, rest.length - close.length).trim().isEmpty ? null : 1;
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
    final close = _open.firstMatch(parser.current.content)![1] == r'$$' ? r'$$' : r'\]';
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

Widget _math(String tex, {required bool display, required TextStyle? style, required String source}) {
  return Math.tex(
    tex,
    mathStyle: display ? MathStyle.display : MathStyle.text,
    textStyle: style,
    // Not valid TeX (or a false-positive match): show what was typed.
    onErrorFallback: (_) => Text(source, style: style),
  );
}

class _InlineMathBuilder extends MarkdownElementBuilder {
  @override
  Widget? visitElementAfterWithContext(
    BuildContext context,
    md.Element element,
    TextStyle? preferredStyle,
    TextStyle? parentStyle,
  ) {
    // A `Text.rich` holding a `WidgetSpan` (rather than a bare widget) so
    // flutter_markdown_plus merges it into the surrounding paragraph's
    // text instead of breaking the line around it.
    return Text.rich(
      WidgetSpan(
        alignment: PlaceholderAlignment.middle,
        child: _math(
          element.textContent,
          display: element.attributes['display'] == 'true',
          style: parentStyle,
          source: element.attributes['source']!,
        ),
      ),
    );
  }
}

class _BlockMathBuilder extends MarkdownElementBuilder {
  final TextStyle? style;

  /// Wide equations scroll sideways in the viewer; the card preview
  /// shrinks them to fit instead (it ignores touches anyway).
  final bool scrollable;

  _BlockMathBuilder({required this.style, required this.scrollable});

  @override
  bool isBlockElement() => true;

  @override
  Widget? visitElementAfterWithContext(
    BuildContext context,
    md.Element element,
    TextStyle? preferredStyle,
    TextStyle? parentStyle,
  ) {
    final math = _math(element.textContent, display: true, style: style, source: element.attributes['source']!);
    // A little air above/below: display math's limits and fractions
    // otherwise crowd the paragraphs around it.
    return Padding(
      padding: EdgeInsets.symmetric(vertical: scrollable ? 6 : 2),
      child: Center(
        child: scrollable
            ? SingleChildScrollView(scrollDirection: Axis.horizontal, child: math)
            : FittedBox(fit: BoxFit.scaleDown, child: math),
      ),
    );
  }
}
