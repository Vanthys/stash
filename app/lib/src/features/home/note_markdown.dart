// Markdown with TeX math. `$` follows Pandoc's strict rules so "$5 and $10"
// stays text; invalid TeX falls back to its source.
// flutter_markdown_plus still takes the old ThemeData; MaterialUiCompatibilityBridge in main.dart provides it.
// ignore: deprecated_member_use
import 'package:flutter/material.dart' as legacy show Theme, ThemeData;
import 'package:material_ui/material_ui.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:flutter_math_fork/flutter_math.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:url_launcher/url_launcher.dart';

const _inlineTag = 'math-inline';
const _blockTag = 'math-block';

class NoteMarkdown extends StatelessWidget {
  final String data;

  /// Card preview: no selection or links, and images aren't fetched so the grid makes no network requests.
  final bool compact;

  const NoteMarkdown({super.key, required this.data, this.compact = false});

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final legacyTheme = legacy.Theme.of(context);
    final sheet = compact
        ? _compactStyleSheet(legacyTheme)
        : MarkdownStyleSheet.fromTheme(legacyTheme);
    return MarkdownBody(
      data: data,
      selectable: !compact,
      styleSheet: sheet,
      blockSyntaxes: [_MathBlockSyntax()],
      inlineSyntaxes: [_MathInlineSyntax()],
      builders: _builders(sheet, compact),
      imageBuilder: compact
          ? (uri, title, alt) => _imagePlaceholder(theme, alt)
          : null,
      onTapLink: compact ? null : _openLink,
    );
  }

  static Map<String, MarkdownElementBuilder> _builders(
    MarkdownStyleSheet sheet,
    bool compact,
  ) => {
    _inlineTag: _InlineMathBuilder(),
    _blockTag: _BlockMathBuilder(style: sheet.p, scrollable: !compact),
  };

  static void _openLink(String text, String? href, String? title) {
    final uri = href == null ? null : Uri.tryParse(href);
    if (uri != null) launchUrl(uri, mode: LaunchMode.externalApplication);
  }

  static MarkdownStyleSheet _compactStyleSheet(legacy.ThemeData theme) {
    final base = MarkdownStyleSheet.fromTheme(theme);
    TextStyle? heading(TextStyle? style, double size) => style?.copyWith(
      fontSize: size,
      fontWeight: FontWeight.w600,
      height: 1.2,
    );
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
            child: Text(
              alt,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(fontSize: 12, color: color),
            ),
          ),
        ],
      ],
    );
  }
}

/// Full-size [NoteMarkdown] as a sliver: top-level blocks are laid out only as they scroll into view.
class NoteMarkdownSliver extends StatelessWidget {
  final String data;

  const NoteMarkdownSliver({super.key, required this.data});

  @override
  Widget build(BuildContext context) {
    final sheet = MarkdownStyleSheet.fromTheme(legacy.Theme.of(context));
    return _BlockList(
      data: data,
      selectable: true,
      styleSheet: sheet,
      blockSyntaxes: [_MathBlockSyntax()],
      inlineSyntaxes: [_MathInlineSyntax()],
      builders: NoteMarkdown._builders(sheet, false),
      onTapLink: NoteMarkdown._openLink,
    );
  }
}

class _BlockList extends MarkdownWidget {
  const _BlockList({
    required super.data,
    super.selectable,
    super.styleSheet,
    super.blockSyntaxes,
    super.inlineSyntaxes,
    super.builders,
    super.onTapLink,
  });

  @override
  Widget build(BuildContext context, List<Widget>? children) {
    final blocks = children ?? const <Widget>[];
    return SliverList.builder(
      itemCount: blocks.length,
      itemBuilder: (context, i) => blocks[i],
    );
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

Widget _math(
  String tex, {
  required bool display,
  required TextStyle? style,
  required String source,
}) {
  return Math.tex(
    tex,
    mathStyle: display ? MathStyle.display : MathStyle.text,
    textStyle: style,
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
    // A WidgetSpan keeps it in the paragraph instead of breaking the line.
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
    final math = _math(
      element.textContent,
      display: true,
      style: style,
      source: element.attributes['source']!,
    );
    return Padding(
      padding: EdgeInsets.symmetric(vertical: scrollable ? 6 : 2),
      child: Center(
        child: scrollable
            ? SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: math,
              )
            : FittedBox(fit: BoxFit.scaleDown, child: math),
      ),
    );
  }
}
