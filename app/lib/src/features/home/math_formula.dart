// Note math: laid out on IBM Plex Math by the bridge, painted here from the
// font's glyph outlines.
import 'package:material_ui/material_ui.dart';

import '../../rust/api/math.dart' as rust;

/// Lays out a formula in Typst math, or LaTeX when [latex]. `null` if it
/// doesn't parse. The bridge in the app; widget tests, which run without it,
/// swap it.
@visibleForTesting
rust.MathLayout? Function(
  String source, {
  required bool latex,
  required bool display,
})
layoutMath = (source, {required latex, required display}) =>
    rust.layoutMath(source: source, latex: latex, display: display);

/// A glyph's outline. The bridge in the app; swapped in widget tests.
@visibleForTesting
rust.MathOutline Function(int id) mathGlyphOutline = (id) =>
    rust.mathGlyphOutline(id: id);

final _layouts = <(String, bool, bool), rust.MathLayout?>{};
Object? _layoutsFor;

/// [layoutMath], remembered.
rust.MathLayout? mathLayout(
  String source, {
  required bool latex,
  required bool display,
}) {
  if (!identical(_layoutsFor, layoutMath) || _layouts.length > 1000) {
    _layouts.clear();
    _layoutsFor = layoutMath;
  }
  return _layouts.putIfAbsent((
    source,
    latex,
    display,
  ), () => layoutMath(source, latex: latex, display: display));
}

/// Typst math to LaTeX for copying, `null` if it doesn't parse. The bridge in
/// the app; widget tests, which run without it, swap it.
@visibleForTesting
String? Function(String typst) typstToLatex = (typst) =>
    rust.typstMathToLatex(typst: typst);

final _translations = <String, String?>{};

/// [typstToLatex], remembered.
String? typstLatex(String typst) {
  if (_translations.length > 1000) _translations.clear();
  return _translations.putIfAbsent(typst, () => typstToLatex(typst));
}

final _paths = <int, Path>{};

/// A glyph as a path in em, y down from its baseline origin.
Path _glyph(int id) => _paths.putIfAbsent(id, () {
  final outline = mathGlyphOutline(id);
  final p = outline.points;
  final path = Path();
  var i = 0;
  for (final verb in outline.verbs) {
    switch (verb) {
      case 0:
        path.moveTo(p[i], -p[i + 1]);
        i += 2;
      case 1:
        path.lineTo(p[i], -p[i + 1]);
        i += 2;
      case 2:
        path.quadraticBezierTo(p[i], -p[i + 1], p[i + 2], -p[i + 3]);
        i += 4;
      case 3:
        path.cubicTo(p[i], -p[i + 1], p[i + 2], -p[i + 3], p[i + 4], -p[i + 5]);
        i += 6;
      default:
        path.close();
    }
  }
  return path;
});

/// A laid out formula in the size and color of [style], sitting on its
/// baseline in text.
class MathFormula extends LeafRenderObjectWidget {
  final rust.MathLayout layout;
  final TextStyle? style;

  const MathFormula(this.layout, {super.key, this.style});

  (double, Color) _resolve(BuildContext context) {
    final style = DefaultTextStyle.of(context).style.merge(this.style);
    final size = MediaQuery.textScalerOf(context).scale(style.fontSize ?? 14);
    return (size, style.color ?? const Color(0xFF000000));
  }

  @override
  RenderMathFormula createRenderObject(BuildContext context) {
    final (size, color) = _resolve(context);
    return RenderMathFormula(layout, fontSize: size, color: color);
  }

  @override
  void updateRenderObject(
    BuildContext context,
    RenderMathFormula renderObject,
  ) {
    final (size, color) = _resolve(context);
    renderObject
      ..formula = layout
      ..fontSize = size
      ..color = color;
  }
}

class RenderMathFormula extends RenderBox {
  RenderMathFormula(
    this._formula, {
    required this._fontSize,
    required this._color,
  });

  rust.MathLayout _formula;
  set formula(rust.MathLayout value) {
    if (identical(value, _formula)) return;
    _formula = value;
    markNeedsLayout();
  }

  double _fontSize;
  set fontSize(double value) {
    if (value == _fontSize) return;
    _fontSize = value;
    markNeedsLayout();
  }

  Color _color;
  set color(Color value) {
    if (value == _color) return;
    _color = value;
    markNeedsPaint();
  }

  Size get _natural =>
      Size(_formula.width * _fontSize, _formula.height * _fontSize);

  @override
  double computeMinIntrinsicWidth(double height) => _natural.width;

  @override
  double computeMaxIntrinsicWidth(double height) => _natural.width;

  @override
  double computeMinIntrinsicHeight(double width) => _natural.height;

  @override
  double computeMaxIntrinsicHeight(double width) => _natural.height;

  @override
  Size computeDryLayout(BoxConstraints constraints) =>
      constraints.constrain(_natural);

  @override
  double computeDistanceToActualBaseline(TextBaseline baseline) =>
      _formula.baseline * _fontSize;

  @override
  double computeDryBaseline(
    BoxConstraints constraints,
    TextBaseline baseline,
  ) => _formula.baseline * _fontSize;

  @override
  void performLayout() => size = constraints.constrain(_natural);

  @override
  void paint(PaintingContext context, Offset offset) {
    final canvas = context.canvas;
    final fill = Paint()..color = _color;
    canvas
      ..save()
      ..translate(offset.dx, offset.dy)
      ..scale(_fontSize);
    final g = _formula.glyphs;
    for (final (i, id) in _formula.glyphIds.indexed) {
      canvas
        ..save()
        ..translate(g[i * 3], g[i * 3 + 1])
        ..scale(g[i * 3 + 2])
        ..drawPath(_glyph(id), fill)
        ..restore();
    }
    final r = _formula.rects;
    for (var i = 0; i + 3 < r.length; i += 4) {
      canvas.drawRect(Rect.fromLTWH(r[i], r[i + 1], r[i + 2], r[i + 3]), fill);
    }
    final l = _formula.lines;
    for (var i = 0; i + 4 < l.length; i += 5) {
      canvas.drawLine(
        Offset(l[i], l[i + 1]),
        Offset(l[i + 2], l[i + 3]),
        Paint()
          ..color = _color
          ..strokeWidth = l[i + 4],
      );
    }
    canvas.restore();
  }
}
