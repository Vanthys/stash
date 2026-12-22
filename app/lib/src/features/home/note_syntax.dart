// Parsing notes: GitHub-flavored markdown plus math. `$` follows Pandoc's
// strict rules so "$5 and $10" stays text.
import 'dart:math' as math;

import 'package:markdown/markdown.dart' as md;

const inlineMathTag = 'math-inline';
const blockMathTag = 'math-block';

List<md.Node> parseNote(String data) => md.Document(
  extensionSet: md.ExtensionSet.gitHubFlavored,
  blockSyntaxes: [_MathBlockSyntax(), _TypstDisplaySyntax()],
  inlineSyntaxes: [_MathInlineSyntax()],
  encodeHtml: false,
).parse(data);

/// A LaTeX command (`\frac`) or a braced attachment (`x_{12}`): Typst has
/// neither, so a note with either writes LaTeX.
final _latexMarker = RegExp(r'\\[A-Za-z]|[_^]\{');

/// Whether a note writes its math in Typst. Notes without LaTeX commands or
/// braced attachments do; the simple formulas both share render the same.
bool noteUsesTypstMath(String data) => usesTypstMath(parseNote(data));

bool usesTypstMath(List<md.Node> nodes) {
  var hasMath = false;
  var latex = false;
  void visit(md.Node node) {
    if (latex || node is! md.Element) return;
    if (node.tag == inlineMathTag || node.tag == blockMathTag) {
      hasMath = true;
      if (node.attributes['typst'] != 'true' &&
          _latexMarker.hasMatch(node.textContent)) {
        latex = true;
      }
      return;
    }
    node.children?.forEach(visit);
  }

  nodes.forEach(visit);
  return hasMath && !latex;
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
      md.Element.text(inlineMathTag, tex)
        ..attributes['display'] = '$display'
        ..attributes['source'] = match[0]!,
    );
    return true;
  }
}

/// The line `ahead` of the current one, `null` past the end.
typedef _Lines = String? Function(int ahead);

_Lines _peek(md.BlockParser parser) =>
    (ahead) => (ahead == 0 ? parser.current : parser.peek(ahead))?.content;

/// Where the display formula that [cut] falls inside ends in [text]. `null` if
/// there is none, or if it ends more than [maxLength] past the cut.
int? displayMathEnd(String text, int cut, {int maxLength = 10000}) {
  final limit = math.min(text.length, cut + maxLength);
  final lines = text.substring(0, limit).split('\n');
  var start = 0;
  for (var i = 0; i < lines.length && start < cut;) {
    String? line(int ahead) =>
        i + ahead < lines.length ? lines[i + ahead].trimRight() : null;
    final count =
        _MathBlockSyntax.lineCount(line) ?? _TypstDisplaySyntax.lineCount(line);
    var end = start - 1;
    for (final l in lines.skip(i).take(count ?? 1)) {
      end += l.length + 1;
    }
    if (count != null && end > cut) return end;
    i += count ?? 1;
    start = end + 1;
  }
  return null;
}

/// Display math on its own line(s). An unclosed `$$` stays a paragraph.
class _MathBlockSyntax extends md.BlockSyntax {
  static final _open = RegExp(r'^ {0,3}(\$\$|\\\[)(.*)$');

  @override
  RegExp get pattern => _open;

  @override
  bool canParse(md.BlockParser parser) => lineCount(_peek(parser)) != null;

  /// Null if the first line doesn't open a closed math block.
  static int? lineCount(_Lines lines) {
    final match = _open.firstMatch(lines(0)!);
    if (match == null) return null;
    final close = match[1] == r'$$' ? r'$$' : r'\]';
    final rest = match[2]!.trimRight();
    if (rest.length > close.length && rest.endsWith(close)) {
      return rest.substring(0, rest.length - close.length).trim().isEmpty
          ? null
          : 1;
    }
    for (var ahead = 1; ; ahead++) {
      final line = lines(ahead);
      if (line == null) return null;
      if (line.trimRight().endsWith(close)) return ahead + 1;
    }
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    final count = lineCount(_peek(parser))!;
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
    return md.Element.text(blockMathTag, tex)..attributes['source'] = source;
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
  bool canParse(md.BlockParser parser) => lineCount(_peek(parser)) != null;

  static int? lineCount(_Lines lines) {
    if (!_open.hasMatch(lines(0)!)) return null;
    for (var ahead = 0; ; ahead++) {
      final line = lines(ahead);
      if (line == null || line.trim().isEmpty) return null;
      final text = line.trimRight();
      final closes = RegExp(r'\s\$$').hasMatch(text) && text.trim() != r'$';
      if (closes || (ahead > 0 && text.trim() == r'$')) {
        return ahead + 1;
      }
    }
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    final count = lineCount(_peek(parser))!;
    final lines = <String>[];
    for (var i = 0; i < count; i++) {
      lines.add(parser.current.content);
      parser.advance();
    }
    final source = lines.join('\n');
    final trimmed = source.trim();
    final body = trimmed.substring(1, trimmed.length - 1).trim();
    if (body.isEmpty) return md.Element.text('p', source);
    return md.Element.text(blockMathTag, body)
      ..attributes['source'] = source
      ..attributes['typst'] = 'true';
  }
}
