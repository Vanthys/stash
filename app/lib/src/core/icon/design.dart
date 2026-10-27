/// The app icon's design, shared by the generator (tool/icons/generate.dart),
/// which writes every platform's files, and the app, which draws it at
/// runtime in the system accent colour (see render.dart).
///
/// The icon is three squircle layers stacked on the isometric grid, in one
/// hue. It is built here from code, so there is no source drawing: change the
/// constants below and re-run `just gen-icons`. Every shape is a polygon
/// filled with one colour or a two-stop linear gradient, which keeps it within
/// what Android vector drawables can show.
///
/// Plain Dart, no Flutter: the generator runs on the Dart VM.
library;

import 'dart:math';

/// The hue and saturation (HSL, 0 to 360 and 0 to 100) the icon is drawn in.
/// Lightness comes from the design.
class IconTint {
  const IconTint(this.hue, this.saturation);
  final double hue, saturation;

  /// The forest green the icon was designed in, and the default.
  static const forest = IconTint(110, 32);

  /// The tint for an arbitrary colour, such as a system accent: its hue, with
  /// saturation capped at the presets' so a vivid accent stays as muted as
  /// they are.
  factory IconTint.of(int rgb) {
    final (r, g, b) = (
      (rgb >> 16 & 0xff) / 255,
      (rgb >> 8 & 0xff) / 255,
      (rgb & 0xff) / 255,
    );
    final hi = max(r, max(g, b)), lo = min(r, min(g, b));
    final chroma = hi - lo;
    if (chroma == 0) return const IconTint(0, 0);
    final light = (hi + lo) / 2;
    final saturation = chroma / (1 - (2 * light - 1).abs());
    final hue = hi == r
        ? 60 * (((g - b) / chroma) % 6)
        : hi == g
        ? 60 * ((b - r) / chroma + 2)
        : 60 * ((r - g) / chroma + 4);
    return IconTint(hue, min(forest.saturation, saturation * 100));
  }
}

/// The pre-made icons, one per accent colour (`AccentColor` in
/// lib/src/core/services/theme_settings.dart) and named after it. Hues follow
/// each accent's seed colour. The first is the default.
const iconPresets = [
  ('green', IconTint.forest),
  ('neutral', IconTint(110, 0)),
  ('teal', IconTint(174, 32)),
  ('blue', IconTint(207, 32)),
  ('indigo', IconTint(231, 32)),
  ('purple', IconTint(262, 32)),
  ('pink', IconTint(340, 32)),
  ('red', IconTint(4, 32)),
  ('orange', IconTint(14, 32)),
];

/// Lightness of each layer, bottom to top. Faces run from +8 to -4 of it, edges sit at -16.
const _lights = [34.0, 46.0, 58.0];

/// Behind the icon where a platform needs an opaque square: Android's
/// adaptive background, iOS, and web maskable icons. A dark gradient of the
/// tint's hue, top to bottom, leaning slightly to the right.
(int, int) _background(IconTint t) {
  final s = t.saturation / IconTint.forest.saturation;
  return (hsl(t.hue, 25 * s, 20), hsl(t.hue, 27 * s, 10));
}

const _backgroundAngle = 160.0;

/// Opacity of each layer of the monochrome icon, bottom to top.
const _monochromeOpacity = [0.45, 0.72, 1.0];

/// Space between the layers of the monochrome icon, in the same units as the
/// stack (154 wide). Smaller icons get wider gaps, so they stay open at 16px.
double gapFor(int size) => size <= 20 ? 14 : (size <= 32 ? 10 : 6);

/// Layer thickness. Smaller icons get thinner layers and so wider gaps,
/// which keeps the layers apart at 16px.
const depth = 12.0;
double depthFor(int size) => size <= 20 ? 3 : (size <= 32 ? 6 : depth);

// --- Geometry ----------------------------------------------------------------

class IconPoint {
  const IconPoint(this.x, this.y);
  final double x, y;
}

sealed class IconPaint {}

class Solid extends IconPaint {
  Solid(this.color);
  final int color;
}

class Gradient extends IconPaint {
  Gradient(this.start, this.end, this.from, this.to);
  final IconPoint start, end;
  final int from, to;
}

/// A fill in the one colour the platform picks, for the monochrome icon.
class Ink extends IconPaint {
  Ink(this.opacity);
  final double opacity;
}

/// A polygon and how to fill it.
class IconShape {
  IconShape(this.points, this.paint);
  final List<IconPoint> points;
  final IconPaint paint;

  IconShape map(IconPoint Function(IconPoint) f) =>
      IconShape(points.map(f).toList(), switch (paint) {
        Gradient(:final start, :final end, :final from, :final to) => Gradient(
          f(start),
          f(end),
          from,
          to,
        ),
        final other => other,
      });
}

/// A squircle (|x|^5 + |y|^5 = 1) from -1 to 1.
final _unit = List.generate(96, (i) {
  final a = i / 96 * 2 * pi;
  double axis(double v) => v.sign * pow(v.abs(), 2 / 5).toDouble();
  return IconPoint(axis(cos(a)), axis(sin(a)));
});

/// Lays a unit point flat on the isometric grid, centred on (0, cy).
IconPoint _flat(IconPoint p, double cy) =>
    IconPoint((p.x - p.y) * 44, cy + (p.x + p.y) * 25.5);

/// The outline around [points], clockwise on screen.
List<IconPoint> _hull(List<IconPoint> points) {
  final sorted = [...points]
    ..sort((a, b) => a.x != b.x ? a.x.compareTo(b.x) : a.y.compareTo(b.y));
  double cross(IconPoint o, IconPoint a, IconPoint b) =>
      (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
  List<IconPoint> half(Iterable<IconPoint> list) {
    final out = <IconPoint>[];
    for (final q in list) {
      while (out.length >= 2 && cross(out[out.length - 2], out.last, q) <= 0) {
        out.removeLast();
      }
      out.add(q);
    }
    return out..removeLast();
  }

  return [...half(sorted), ...half(sorted.reversed)];
}

/// Each layer's face centre, bottom to top, with the stack centred on the
/// origin and as tall as it is wide.
List<double> _layerCentres(double depth) {
  final face = _unit.map((p) => _flat(p, 0)).toList();
  final width = face.map((p) => p.x).reduce(max) * 2;
  final top = face.map((p) => p.y).reduce(min);
  final step = (width + 2 * top - depth) / 2;
  final first = -width / 2 - top;
  return [for (var i = 0; i < 3; i++) first + (2 - i) * step];
}

/// The icon. Each layer is its edge (the hull of its face and the face moved
/// down by [depth]), then its face.
List<IconShape> icon({required double depth, IconTint tint = IconTint.forest}) {
  final reach = _unit.map((p) => _flat(p, 0).x).reduce(max);
  final shapes = <IconShape>[];
  for (final (i, cy) in _layerCentres(depth).indexed) {
    final top = _unit.map((p) => _flat(p, cy)).toList();
    final edge = _hull([
      ...top,
      for (final p in top) IconPoint(p.x, p.y + depth),
    ]);
    final light = _lights[i];
    shapes.add(
      IconShape(edge, Solid(hsl(tint.hue, tint.saturation, light - 16))),
    );
    shapes.add(
      IconShape(
        top,
        Gradient(
          IconPoint(-reach, cy - reach * 25.5 / 44),
          IconPoint(reach, cy + reach * 25.5 / 44),
          hsl(tint.hue, tint.saturation, light + 8),
          hsl(tint.hue, tint.saturation, light - 4),
        ),
      ),
    );
  }
  return shapes;
}

/// The icon as a filled silhouette, for monochrome use: the platform picks
/// the one colour. Each layer is its outline, cut back by [gap] where the
/// layer above covers it, and the lower layers fade so the stack still reads
/// as one at 16px.
List<IconShape> silhouette({required double depth, required double gap}) {
  final edges = [
    for (final cy in _layerCentres(depth))
      _hull([
        for (final p in _unit) ...[_flat(p, cy), _flat(p, cy + depth)],
      ]),
  ];
  return [
    for (var i = 0; i < 3; i++)
      if (i == 2 ? edges[i] : _subtract(edges[i], _grow(edges[i + 1], gap))
          case final visible?)
        IconShape(visible, Ink(_monochromeOpacity[i])),
  ];
}

/// [points] in clockwise order on screen.
List<IconPoint> _clockwise(List<IconPoint> points) {
  var area = 0.0;
  for (var i = 0; i < points.length; i++) {
    final (a, b) = (points[i], points[(i + 1) % points.length]);
    area += a.x * b.y - b.x * a.y;
  }
  return area >= 0 ? points : points.reversed.toList();
}

/// Whether [p] lies inside the convex, clockwise [polygon].
bool _inside(List<IconPoint> polygon, IconPoint p) {
  for (var i = 0; i < polygon.length; i++) {
    final (a, b) = (polygon[i], polygon[(i + 1) % polygon.length]);
    if ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x) < 0) return false;
  }
  return true;
}

/// Where the segment from [p] to [q] crosses [polygon]'s boundary, and the
/// index of the edge it crosses.
(IconPoint, int) _crossing(List<IconPoint> polygon, IconPoint p, IconPoint q) {
  final (rx, ry) = (q.x - p.x, q.y - p.y);
  for (var j = 0; j < polygon.length; j++) {
    final (a, b) = (polygon[j], polygon[(j + 1) % polygon.length]);
    final (sx, sy) = (b.x - a.x, b.y - a.y);
    final d = rx * sy - ry * sx;
    if (d == 0) continue;
    final t = ((a.x - p.x) * sy - (a.y - p.y) * sx) / d;
    final u = ((a.x - p.x) * ry - (a.y - p.y) * rx) / d;
    if (t >= 0 && t <= 1 && u >= 0 && u <= 1) {
      return (IconPoint(p.x + t * rx, p.y + t * ry), j);
    }
  }
  throw StateError('segment does not cross the polygon');
}

/// The part of convex [a] outside convex [b], or null if [b] covers it all.
/// The boundaries may cross only twice, as they do for the offset copies of
/// one shape subtracted here.
List<IconPoint>? _subtract(List<IconPoint> a, List<IconPoint> b) {
  a = _clockwise(a);
  b = _clockwise(b);
  final start = a.indexWhere((p) => !_inside(b, p));
  if (start < 0) return null;
  final out = <IconPoint>[];
  var entry = 0;
  for (var k = 0; k < a.length; k++) {
    final p = a[(start + k) % a.length], q = a[(start + k + 1) % a.length];
    final pIn = _inside(b, p);
    if (!pIn) out.add(p);
    if (pIn == _inside(b, q)) continue;
    final (x, edge) = _crossing(b, p, q);
    if (!pIn) {
      entry = edge;
      out.add(x);
    } else {
      // Back along [b], against its direction, from where [a] went in.
      for (var i = entry; i != edge; i = (i - 1 + b.length) % b.length) {
        out.add(b[i]);
      }
      out.add(x);
    }
  }
  return out;
}

/// Convex [polygon] grown by [r] all round.
List<IconPoint> _grow(List<IconPoint> polygon, double r) => _hull([
  for (final p in polygon)
    for (var k = 0; k < 16; k++)
      IconPoint(p.x + r * cos(k * pi / 8), p.y + r * sin(k * pi / 8)),
]);

/// [shapes] scaled so their widest extent covers [fraction] of a [size] square, centred in it.
List<IconShape> fit(List<IconShape> shapes, double size, double fraction) {
  final points = shapes.expand((s) => s.points);
  final (minX, maxX) = (
    points.map((p) => p.x).reduce(min),
    points.map((p) => p.x).reduce(max),
  );
  final (minY, maxY) = (
    points.map((p) => p.y).reduce(min),
    points.map((p) => p.y).reduce(max),
  );
  final scale = size * fraction / max(maxX - minX, maxY - minY);
  final (cx, cy) = ((minX + maxX) / 2, (minY + maxY) / 2);
  return [
    for (final s in shapes)
      s.map(
        (p) => IconPoint(
          size / 2 + (p.x - cx) * scale,
          size / 2 + (p.y - cy) * scale,
        ),
      ),
  ];
}

/// Like [fit], but so every point lies within [radius] of the centre: for
/// masks that may be circles, such as Android's adaptive icon.
List<IconShape> fitCircle(List<IconShape> shapes, double size, double radius) {
  final points = shapes.expand((s) => s.points);
  final reach = points.map((p) => sqrt(p.x * p.x + p.y * p.y)).reduce(max);
  final scale = radius / reach;
  return [
    for (final s in shapes)
      s.map((p) => IconPoint(size / 2 + p.x * scale, size / 2 + p.y * scale)),
  ];
}

/// The background gradient filling a [size] square, its line running at
/// [_backgroundAngle] (clockwise from up) and reaching the corners, as in CSS.
IconShape backdrop(double size, [IconTint tint = IconTint.forest]) {
  final (from, to) = _background(tint);
  final a = _backgroundAngle * pi / 180;
  final (dx, dy) = (sin(a), -cos(a));
  final half = size * (dx.abs() + dy.abs()) / 2;
  final c = size / 2;
  return IconShape(
    [
      const IconPoint(0, 0),
      IconPoint(size, 0),
      IconPoint(size, size),
      IconPoint(0, size),
    ],
    Gradient(
      IconPoint(c - dx * half, c - dy * half),
      IconPoint(c + dx * half, c + dy * half),
      from,
      to,
    ),
  );
}

// --- Colour ----------------------------------------------------------------

/// 0xRRGGBB for an HSL colour.
int hsl(double h, double s, double l) {
  s /= 100;
  l /= 100;
  int channel(int n) {
    final k = (n + h / 30) % 12;
    final c = l - s * min(l, 1 - l) * max(-1.0, min(min(k - 3, 9 - k), 1.0));
    return (c * 255).round().clamp(0, 255);
  }

  return channel(0) << 16 | channel(8) << 8 | channel(4);
}
