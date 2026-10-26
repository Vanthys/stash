/// Generates the app icon for every platform: `just gen-icons`.
///
/// The icon is three squircle layers stacked on the isometric grid, in one
/// hue per accent colour. It is built here from code, so there is no source
/// drawing: change the constants below and re-run. Every shape is a polygon
/// filled with one colour or a two-stop linear gradient, which keeps it within
/// what Android vector drawables can show, and lets [_rasterize] draw it
/// without an SVG renderer.
library;

import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:image/image.dart' as img;

// --- Design ----------------------------------------------------------------

/// One colouring of the icon, named after the accent colour it goes with
/// (`AccentColor` in lib/src/core/services/theme_settings.dart).
class _Variant {
  const _Variant(this.name, this.hue, this.saturation);
  final String name;
  final double hue, saturation;
}

/// The forest green the icon was designed in, and the default.
const _forest = _Variant('green', 110, 32);

/// Hues follow each accent's seed colour.
const _variants = [
  _forest,
  _Variant('neutral', 110, 0),
  _Variant('teal', 174, 32),
  _Variant('blue', 207, 32),
  _Variant('indigo', 231, 32),
  _Variant('purple', 262, 32),
  _Variant('pink', 340, 32),
  _Variant('red', 4, 32),
  _Variant('orange', 14, 32),
];

/// Lightness of each layer, bottom to top. Faces run from +8 to -4 of it, edges sit at -16.
const _lights = [34.0, 46.0, 58.0];

/// Behind the icon where a platform needs an opaque square: Android's
/// adaptive background, iOS, and web maskable icons. A dark gradient of the
/// variant's hue, top to bottom, leaning slightly to the right.
(int, int) _background(_Variant v) {
  final s = v.saturation / _forest.saturation;
  return (_hsl(v.hue, 25 * s, 20), _hsl(v.hue, 27 * s, 10));
}

const _backgroundAngle = 160.0;

/// Opacity of each layer of the monochrome icon, bottom to top.
const _monochromeOpacity = [0.45, 0.72, 1.0];

/// Space between the layers of the monochrome icon, in the same units as the
/// stack (154 wide). Smaller icons get wider gaps, so they stay open at 16px.
double _gapFor(int size) => size <= 20 ? 14 : (size <= 32 ? 10 : 6);

/// Layer thickness. Smaller icons get thinner layers and so wider gaps,
/// which keeps the layers apart at 16px.
const _depth = 12.0;
double _depthFor(int size) => size <= 20 ? 3 : (size <= 32 ? 6 : _depth);

// --- Geometry ----------------------------------------------------------------

class _Point {
  const _Point(this.x, this.y);
  final double x, y;
}

sealed class _Paint {}

class _Solid extends _Paint {
  _Solid(this.color);
  final int color;
}

class _Gradient extends _Paint {
  _Gradient(this.start, this.end, this.from, this.to);
  final _Point start, end;
  final int from, to;
}

/// A fill in the one colour the platform picks, for the monochrome icon.
class _Ink extends _Paint {
  _Ink(this.opacity);
  final double opacity;
}

/// A polygon and how to fill it.
class _Shape {
  _Shape(this.points, this.paint);
  final List<_Point> points;
  final _Paint paint;

  _Shape map(_Point Function(_Point) f) =>
      _Shape(points.map(f).toList(), switch (paint) {
        _Gradient(:final start, :final end, :final from, :final to) =>
          _Gradient(f(start), f(end), from, to),
        final other => other,
      });
}

/// A squircle (|x|^5 + |y|^5 = 1) from -1 to 1.
final _unit = List.generate(96, (i) {
  final a = i / 96 * 2 * pi;
  double axis(double v) => v.sign * pow(v.abs(), 2 / 5).toDouble();
  return _Point(axis(cos(a)), axis(sin(a)));
});

/// Lays a unit point flat on the isometric grid, centred on (0, cy).
_Point _flat(_Point p, double cy) =>
    _Point((p.x - p.y) * 44, cy + (p.x + p.y) * 25.5);

/// The outline around [points], clockwise on screen.
List<_Point> _hull(List<_Point> points) {
  final sorted = [...points]
    ..sort((a, b) => a.x != b.x ? a.x.compareTo(b.x) : a.y.compareTo(b.y));
  double cross(_Point o, _Point a, _Point b) =>
      (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
  List<_Point> half(Iterable<_Point> list) {
    final out = <_Point>[];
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
List<_Shape> _icon({required double depth, _Variant variant = _forest}) {
  final reach = _unit.map((p) => _flat(p, 0).x).reduce(max);
  final shapes = <_Shape>[];
  for (final (i, cy) in _layerCentres(depth).indexed) {
    final top = _unit.map((p) => _flat(p, cy)).toList();
    final edge = _hull([...top, for (final p in top) _Point(p.x, p.y + depth)]);
    final light = _lights[i];
    shapes.add(
      _Shape(edge, _Solid(_hsl(variant.hue, variant.saturation, light - 16))),
    );
    shapes.add(
      _Shape(
        top,
        _Gradient(
          _Point(-reach, cy - reach * 25.5 / 44),
          _Point(reach, cy + reach * 25.5 / 44),
          _hsl(variant.hue, variant.saturation, light + 8),
          _hsl(variant.hue, variant.saturation, light - 4),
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
List<_Shape> _silhouette({required double depth, required double gap}) {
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
        _Shape(visible, _Ink(_monochromeOpacity[i])),
  ];
}

/// [points] in clockwise order on screen.
List<_Point> _clockwise(List<_Point> points) {
  var area = 0.0;
  for (var i = 0; i < points.length; i++) {
    final (a, b) = (points[i], points[(i + 1) % points.length]);
    area += a.x * b.y - b.x * a.y;
  }
  return area >= 0 ? points : points.reversed.toList();
}

/// Whether [p] lies inside the convex, clockwise [polygon].
bool _inside(List<_Point> polygon, _Point p) {
  for (var i = 0; i < polygon.length; i++) {
    final (a, b) = (polygon[i], polygon[(i + 1) % polygon.length]);
    if ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x) < 0) return false;
  }
  return true;
}

/// Where the segment from [p] to [q] crosses [polygon]'s boundary, and the
/// index of the edge it crosses.
(_Point, int) _crossing(List<_Point> polygon, _Point p, _Point q) {
  final (rx, ry) = (q.x - p.x, q.y - p.y);
  for (var j = 0; j < polygon.length; j++) {
    final (a, b) = (polygon[j], polygon[(j + 1) % polygon.length]);
    final (sx, sy) = (b.x - a.x, b.y - a.y);
    final d = rx * sy - ry * sx;
    if (d == 0) continue;
    final t = ((a.x - p.x) * sy - (a.y - p.y) * sx) / d;
    final u = ((a.x - p.x) * ry - (a.y - p.y) * rx) / d;
    if (t >= 0 && t <= 1 && u >= 0 && u <= 1) {
      return (_Point(p.x + t * rx, p.y + t * ry), j);
    }
  }
  throw StateError('segment does not cross the polygon');
}

/// The part of convex [a] outside convex [b], or null if [b] covers it all.
/// The boundaries may cross only twice, as they do for the offset copies of
/// one shape subtracted here.
List<_Point>? _subtract(List<_Point> a, List<_Point> b) {
  a = _clockwise(a);
  b = _clockwise(b);
  final start = a.indexWhere((p) => !_inside(b, p));
  if (start < 0) return null;
  final out = <_Point>[];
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
List<_Point> _grow(List<_Point> polygon, double r) => _hull([
  for (final p in polygon)
    for (var k = 0; k < 16; k++)
      _Point(p.x + r * cos(k * pi / 8), p.y + r * sin(k * pi / 8)),
]);

/// [shapes] scaled so their widest extent covers [fraction] of a [size] square, centred in it.
List<_Shape> _fit(List<_Shape> shapes, double size, double fraction) {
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
        (p) => _Point(
          size / 2 + (p.x - cx) * scale,
          size / 2 + (p.y - cy) * scale,
        ),
      ),
  ];
}

/// Like [_fit], but so every point lies within [radius] of the centre: for
/// masks that may be circles, such as Android's adaptive icon.
List<_Shape> _fitCircle(List<_Shape> shapes, double size, double radius) {
  final points = shapes.expand((s) => s.points);
  final reach = points.map((p) => sqrt(p.x * p.x + p.y * p.y)).reduce(max);
  final scale = radius / reach;
  return [
    for (final s in shapes)
      s.map((p) => _Point(size / 2 + p.x * scale, size / 2 + p.y * scale)),
  ];
}

// --- Colour ----------------------------------------------------------------

int _hsl(double h, double s, double l) {
  s /= 100;
  l /= 100;
  int channel(int n) {
    final k = (n + h / 30) % 12;
    final c = l - s * min(l, 1 - l) * max(-1.0, min(min(k - 3, 9 - k), 1.0));
    return (c * 255).round().clamp(0, 255);
  }

  return channel(0) << 16 | channel(8) << 8 | channel(4);
}

String _hex(int rgb) =>
    '#${rgb.toRadixString(16).padLeft(6, '0').toUpperCase()}';

// --- Vector output -----------------------------------------------------------

String _num(double v) => (v * 100).round() / 100 == v.roundToDouble()
    ? '${v.round()}'
    : '${(v * 100).round() / 100}';

String _pathData(_Shape shape) =>
    '${shape.points.indexed.map((e) => '${e.$1 == 0 ? 'M' : 'L'}${_num(e.$2.x)},${_num(e.$2.y)}').join(' ')}'
    ' Z';

String _svg(List<_Shape> shapes) {
  final defs = <String>[];
  final paths = <String>[];
  for (final shape in shapes) {
    final d = _pathData(shape);
    switch (shape.paint) {
      case _Solid(:final color):
        paths.add('  <path d="$d" fill="${_hex(color)}"/>');
      case _Ink(:final opacity):
        paths.add(
          '  <path d="$d" fill="currentColor" fill-rule="evenodd"'
          '${opacity < 1 ? ' fill-opacity="${_num(opacity)}"' : ''}/>',
        );
      case _Gradient(:final start, :final end, :final from, :final to):
        final id = 'g${defs.length}';
        defs.add(
          '    <linearGradient id="$id" gradientUnits="userSpaceOnUse" '
          'x1="${_num(start.x)}" y1="${_num(start.y)}" x2="${_num(end.x)}" y2="${_num(end.y)}">'
          '<stop offset="0" stop-color="${_hex(from)}"/><stop offset="1" stop-color="${_hex(to)}"/></linearGradient>',
        );
        paths.add('  <path d="$d" fill="url(#$id)"/>');
    }
  }
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">',
    '  <!-- Generated by app/tool/icons/generate.dart. Do not edit; run `just gen-icons`. -->',
    if (defs.isNotEmpty) ...['  <defs>', ...defs, '  </defs>'],
    ...paths,
    '</svg>',
    '',
  ].join('\n');
}

String _vectorDrawable(List<_Shape> shapes) {
  final paths = <String>[];
  for (final shape in shapes) {
    final d = _pathData(shape);
    switch (shape.paint) {
      case _Solid(:final color):
        paths.add(
          '    <path android:pathData="$d" android:fillColor="${_hex(color)}" />',
        );
      case _Ink(:final opacity):
        paths.add(
          '    <path android:pathData="$d" android:fillColor="#FFFFFF" android:fillType="evenOdd"'
          '${opacity < 1 ? ' android:fillAlpha="${_num(opacity)}"' : ''} />',
        );
      case _Gradient(:final start, :final end, :final from, :final to):
        paths.add('''
    <path android:pathData="$d">
        <aapt:attr name="android:fillColor">
            <gradient android:type="linear"
                android:startX="${_num(start.x)}" android:startY="${_num(start.y)}"
                android:endX="${_num(end.x)}" android:endY="${_num(end.y)}">
                <item android:offset="0" android:color="${_hex(from)}" />
                <item android:offset="1" android:color="${_hex(to)}" />
            </gradient>
        </aapt:attr>
    </path>''');
    }
  }
  return '''
<?xml version="1.0" encoding="utf-8"?>
<!-- Generated by app/tool/icons/generate.dart. Do not edit; run `just gen-icons`. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:aapt="http://schemas.android.com/aapt"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
${paths.join('\n')}
</vector>
''';
}

// --- Raster output -------------------------------------------------------------

/// Draws [shapes] onto a transparent [size] square, with [_Ink] in [ink].
/// Coverage is exact across each pixel and sampled at 4 heights within it.
/// Polygons fill by the even-odd rule, so they need not be convex.
img.Image _rasterize(List<_Shape> shapes, int size, {int ink = 0xFFFFFF}) {
  const rows = 4;
  // Straight (not premultiplied) RGBA, 0 to 1.
  final px = Float64List(size * size * 4);
  final coverage = Float64List(size);
  for (final shape in shapes) {
    final pts = shape.points;
    final top = max(0, pts.map((p) => p.y).reduce(min).floor());
    final bottom = min(size, pts.map((p) => p.y).reduce(max).ceil());
    for (var y = top; y < bottom; y++) {
      coverage.fillRange(0, size, 0);
      var (lo, hi) = (size, 0);
      for (var r = 0; r < rows; r++) {
        final sy = y + (r + 0.5) / rows;
        final crossings = <double>[];
        for (var i = 0; i < pts.length; i++) {
          final (a, b) = (pts[i], pts[(i + 1) % pts.length]);
          if ((a.y <= sy && sy < b.y) || (b.y <= sy && sy < a.y)) {
            crossings.add(a.x + (sy - a.y) / (b.y - a.y) * (b.x - a.x));
          }
        }
        crossings.sort();
        for (var k = 0; k + 1 < crossings.length; k += 2) {
          final (left, right) = (crossings[k], crossings[k + 1]);
          final from = max(0, left.floor()), to = min(size, right.ceil());
          for (var x = from; x < to; x++) {
            final overlap = min(x + 1.0, right) - max(x.toDouble(), left);
            if (overlap > 0) coverage[x] += overlap / rows;
          }
          lo = min(lo, from);
          hi = max(hi, to);
        }
      }
      for (var x = lo; x < hi; x++) {
        final cover = coverage[x];
        if (cover <= 0) continue;
        final (color, opacity) = switch (shape.paint) {
          _Solid(:final color) => (color, 1.0),
          _Gradient g => (_gradientAt(g, x + 0.5, y + 0.5), 1.0),
          _Ink(:final opacity) => (ink, opacity),
        };
        final a = min(1.0, cover) * opacity;
        final i = (y * size + x) * 4;
        final dstA = px[i + 3];
        final outA = a + dstA * (1 - a);
        for (var c = 0; c < 3; c++) {
          final src = (color >> (16 - 8 * c) & 0xff) / 255;
          px[i + c] = (src * a + px[i + c] * dstA * (1 - a)) / outA;
        }
        px[i + 3] = outA;
      }
    }
  }
  final image = img.Image(width: size, height: size, numChannels: 4);
  for (var y = 0; y < size; y++) {
    for (var x = 0; x < size; x++) {
      final i = (y * size + x) * 4;
      int byte(double v) => (v * 255).round().clamp(0, 255);
      image.setPixelRgba(
        x,
        y,
        byte(px[i]),
        byte(px[i + 1]),
        byte(px[i + 2]),
        byte(px[i + 3]),
      );
    }
  }
  return image;
}

int _gradientAt(_Gradient g, double x, double y) {
  final (dx, dy) = (g.end.x - g.start.x, g.end.y - g.start.y);
  final t =
      (((x - g.start.x) * dx + (y - g.start.y) * dy) / (dx * dx + dy * dy))
          .clamp(0.0, 1.0);
  int mix(int shift) =>
      ((g.from >> shift & 0xff) * (1 - t) + (g.to >> shift & 0xff) * t).round();
  return mix(16) << 16 | mix(8) << 8 | mix(0);
}

/// The icon at [size] pixels, its widest extent covering [fraction] of it.
img.Image _png(
  int size,
  double fraction, {
  bool backdrop = false,
  _Variant variant = _forest,
}) {
  final icon = _fit(
    _icon(depth: _depthFor(size), variant: variant),
    size.toDouble(),
    fraction,
  );
  return _rasterize([
    if (backdrop) _backdrop(size.toDouble(), variant),
    ...icon,
  ], size);
}

/// The background gradient filling a [size] square, its line running at
/// [_backgroundAngle] (clockwise from up) and reaching the corners, as in CSS.
_Shape _backdrop(double size, [_Variant variant = _forest]) {
  final (from, to) = _background(variant);
  final a = _backgroundAngle * pi / 180;
  final (dx, dy) = (sin(a), -cos(a));
  final half = size * (dx.abs() + dy.abs()) / 2;
  final c = size / 2;
  return _Shape(
    [const _Point(0, 0), _Point(size, 0), _Point(size, size), _Point(0, size)],
    _Gradient(
      _Point(c - dx * half, c - dy * half),
      _Point(c + dx * half, c + dy * half),
      from,
      to,
    ),
  );
}

// --- Platforms -------------------------------------------------------------

/// The app directory, which this script lives two levels below.
final _app = File(Platform.script.toFilePath()).parent.parent.parent.path;

void _write(String relative, Object content) {
  final file = File('$_app/$relative')..parent.createSync(recursive: true);
  content is String
      ? file.writeAsStringSync(content)
      : file.writeAsBytesSync(content as List<int>);
  stdout.writeln('  $relative');
}

/// [_silhouette] drawn in [ink] at [size] pixels, for tray icons.
img.Image _monochromePng(int size, int ink) => _rasterize(
  _fit(
    _silhouette(depth: _depthFor(size), gap: _gapFor(size)),
    size.toDouble(),
    0.94,
  ),
  size,
  ink: ink,
);

/// The default variant keeps the plain file names, which the build files use.
String _suffix(_Variant v) => v == _forest ? '' : '_${v.name}';

const _generated =
    'Generated by app/tool/icons/generate.dart. Do not edit; run `just gen-icons`.';

void main() {
  stdout.writeln('Writing icons:');

  // Reference drawings, for docs and anywhere else an SVG fits.
  _write('assets/icon/stash.svg', _svg(_fit(_icon(depth: _depth), 256, 0.9)));
  _write(
    'assets/icon/stash-monochrome.svg',
    _svg(_fit(_silhouette(depth: _depth, gap: _gapFor(256)), 256, 0.86)),
  );

  // Every variant as a Flutter asset: the icon picker in settings shows
  // these, and the Linux and macOS runners load them when switching icons.
  for (final v in _variants) {
    _write(
      'assets/icon/app/${v.name}.png',
      img.encodePng(_png(512, 0.9, variant: v)),
    );
  }

  // Tray icons, for when there is a tray: white for dark taskbars, black for
  // light ones. Not bundled until something uses them.
  for (final (tone, ink) in [('white', 0xFFFFFF), ('black', 0x000000)]) {
    const sizes = [16, 20, 24, 32, 48];
    for (final size in sizes) {
      _write(
        'assets/icon/tray/tray_${tone}_$size.png',
        img.encodePng(_monochromePng(size, ink)),
      );
    }
    _write(
      'assets/icon/tray/tray_$tone.ico',
      img.IcoEncoder().encodeImages([
        for (final size in sizes) _monochromePng(size, ink),
      ]),
    );
  }

  // Android: an adaptive icon per variant, each used by one launcher alias in
  // AndroidManifest.xml. The foreground sits in the 66dp safe zone of its
  // 108dp canvas, since launchers may mask it to a circle. The monochrome
  // layer is shared; the system tints it with the theme colour.
  const res = 'android/app/src/main/res';
  _write(
    '$res/drawable/ic_launcher_monochrome.xml',
    _vectorDrawable(
      _fitCircle(_silhouette(depth: _depth, gap: _gapFor(108)), 108, 30),
    ),
  );
  for (final v in _variants) {
    final s = _suffix(v);
    _write(
      '$res/drawable/ic_launcher_foreground$s.xml',
      _vectorDrawable(_fitCircle(_icon(depth: _depth, variant: v), 108, 32)),
    );
    _write(
      '$res/drawable/ic_launcher_background$s.xml',
      _vectorDrawable([_backdrop(108, v)]),
    );
    _write('$res/mipmap-anydpi-v26/ic_launcher$s.xml', '''
<?xml version="1.0" encoding="utf-8"?>
<!-- $_generated -->
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background$s" />
    <foreground android:drawable="@drawable/ic_launcher_foreground$s" />
    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />
</adaptive-icon>
''');
    // Before Android 8, launchers show these as they are.
    for (final (density, size) in [
      ('mdpi', 48),
      ('hdpi', 72),
      ('xhdpi', 96),
      ('xxhdpi', 144),
      ('xxxhdpi', 192),
    ]) {
      _write(
        '$res/mipmap-$density/ic_launcher$s.png',
        img.encodePng(_png(size, 0.9, variant: v)),
      );
    }
  }

  // Windows: one .ico per variant with every size Explorer and the taskbar
  // ask for. The default is also the .exe's own icon; the rest are embedded
  // next to it for windows/runner/app_icon.cpp to switch to.
  for (final v in _variants) {
    _write(
      'windows/runner/resources/app_icon${_suffix(v)}.ico',
      img.IcoEncoder().encodeImages([
        for (final size in [16, 24, 32, 48, 64, 128, 256])
          _png(size, 0.94, variant: v),
      ]),
    );
  }
  String id(_Variant v) =>
      v == _forest ? 'IDI_APP_ICON' : 'IDI_APP_ICON_${v.name.toUpperCase()}';
  final others = _variants.where((v) => v != _forest).toList();
  _write('windows/runner/app_icons.h', '''
// $_generated
#ifndef RUNNER_APP_ICONS_H_
#define RUNNER_APP_ICONS_H_

#include "resource.h"

${[for (final (i, v) in others.indexed) '#define ${id(v)} ${201 + i}'].join('\n')}

#ifndef RC_INVOKED
struct AppIconResource {
  const char* name;
  int id;
};

inline constexpr AppIconResource kAppIcons[] = {
${[for (final v in _variants) '    {"${v.name}", ${id(v)}},'].join('\n')}
};
#endif

#endif  // RUNNER_APP_ICONS_H_
''');
  _write('windows/runner/app_icons.rc', '''
// $_generated
#include "app_icons.h"

${[for (final v in others) '${id(v)} ICON "resources/app_icon${_suffix(v)}.ico"'].join('\n')}
''');

  // Linux: the window icon until the app picks the variant, loaded by
  // linux/runner/my_application.cc.
  _write('linux/runner/resources/app_icon.png', img.encodePng(_png(512, 0.9)));

  // macOS: drawn into the 824px body Apple's grid leaves on a 1024px canvas.
  for (final size in [16, 32, 64, 128, 256, 512, 1024]) {
    _write(
      'macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_$size.png',
      img.encodePng(_png(size, 0.8)),
    );
  }

  // iOS: must be opaque; the system rounds the corners.
  for (final (name, size) in [
    ('20x20@1x', 20), ('20x20@2x', 40), ('20x20@3x', 60), //
    ('29x29@1x', 29), ('29x29@2x', 58), ('29x29@3x', 87),
    ('40x40@1x', 40), ('40x40@2x', 80), ('40x40@3x', 120),
    ('60x60@2x', 120), ('60x60@3x', 180),
    ('76x76@1x', 76), ('76x76@2x', 152), ('83.5x83.5@2x', 167),
    ('1024x1024@1x', 1024),
  ]) {
    _write(
      'ios/Runner/Assets.xcassets/AppIcon.appiconset/Icon-App-$name.png',
      img.encodePng(_png(size, 0.66, backdrop: true)),
    );
  }

  // Web: favicon and manifest icons. Maskable ones keep the art inside the
  // central 80% circle that browsers may crop to.
  _write('web/favicon.png', img.encodePng(_png(32, 1)));
  for (final size in [192, 512]) {
    _write('web/icons/Icon-$size.png', img.encodePng(_png(size, 0.9)));
    _write(
      'web/icons/Icon-maskable-$size.png',
      img.encodePng(_png(size, 0.62, backdrop: true)),
    );
  }
}
