/// Generates the app icon for every platform: `just gen-icons`.
///
/// The icon is three squircle layers stacked on the isometric grid, in one
/// hue. It is built here from code, so there is no source drawing: change the
/// constants below and re-run. Every shape is convex and filled with one colour
/// or a two-stop linear gradient, which keeps it within what Android vector
/// drawables can show, and lets [_rasterize] draw it without an SVG renderer.
library;

import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:image/image.dart' as img;

// --- Design ----------------------------------------------------------------

const _hue = 110.0;
const _saturation = 32.0;

/// Lightness of each layer, bottom to top. Faces run from +8 to -4 of it, edges sit at -16.
const _lights = [34.0, 46.0, 58.0];

/// Behind the icon where a platform needs an opaque square: Android's
/// adaptive background, iOS, and web maskable icons. A dark forest gradient,
/// top to bottom, leaning slightly to the right.
final _backgroundFrom = _hsl(_hue, 25, 20), _backgroundTo = _hsl(_hue, 27, 10);
const _backgroundAngle = 160.0;

/// Line width of the monochrome icon, in the same units as the stack (154 wide).
const _outlineWidth = 7.0;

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

/// A line in the one colour the platform picks, for the monochrome icon.
class _Line extends _Paint {
  _Line(this.width);
  final double width;
}

/// A convex polygon and how to fill it, or a line through [points].
class _Shape {
  _Shape(this.points, this.paint, {this.closed = true});
  final List<_Point> points;
  final _Paint paint;
  final bool closed;

  /// [f] must scale evenly in both directions, as every fit here does.
  _Shape map(_Point Function(_Point) f) =>
      _Shape(points.map(f).toList(), switch (paint) {
        _Gradient(:final start, :final end, :final from, :final to) =>
          _Gradient(f(start), f(end), from, to),
        _Line(:final width) => _Line(
          _distance(f(const _Point(0, 0)), f(_Point(width, 0))),
        ),
        final solid => solid,
      }, closed: closed);
}

double _distance(_Point a, _Point b) =>
    sqrt(pow(a.x - b.x, 2) + pow(a.y - b.y, 2));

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
List<_Shape> _icon({required double depth}) {
  final reach = _unit.map((p) => _flat(p, 0).x).reduce(max);
  final shapes = <_Shape>[];
  for (final (i, cy) in _layerCentres(depth).indexed) {
    final top = _unit.map((p) => _flat(p, cy)).toList();
    final edge = _hull([...top, for (final p in top) _Point(p.x, p.y + depth)]);
    final light = _lights[i];
    shapes.add(_Shape(edge, _Solid(_hsl(_hue, _saturation, light - 16))));
    shapes.add(
      _Shape(
        top,
        _Gradient(
          _Point(-reach, cy - reach * 25.5 / 44),
          _Point(reach, cy + reach * 25.5 / 44),
          _hsl(_hue, _saturation, light + 8),
          _hsl(_hue, _saturation, light - 4),
        ),
      ),
    );
  }
  return shapes;
}

/// The icon as a line drawing, for monochrome use. Each layer is a loop round
/// its visible edge: the front of its face, down a side, back along its
/// bottom and up the other side. The top layer adds the back of its face.
/// The rest of the lower faces is hidden under the layer above anyway.
List<_Shape> _outline({required double depth}) {
  final face = _unit.map((p) => _flat(p, 0)).toList();
  int extreme(bool Function(_Point a, _Point b) better) =>
      face.indexed.reduce((a, b) => better(b.$2, a.$2) ? b : a).$1;
  final left = extreme((a, b) => a.x < b.x),
      right = extreme((a, b) => a.x > b.x);
  final bottom = extreme((a, b) => a.y > b.y);
  // Indices from [from] to [to], going round the squircle in its own order.
  List<int> arc(int from, int to) => [
    for (
      var i = from, n = 0;
      n <= (to - from) % face.length;
      i = (i + 1) % face.length, n++
    )
      i,
  ];
  final leftToRight = arc(left, right);
  final front = leftToRight.contains(bottom)
      ? leftToRight
      : arc(right, left).reversed.toList();
  final back = leftToRight.contains(bottom)
      ? arc(right, left)
      : leftToRight.reversed.toList();

  final line = _Line(_outlineWidth);
  final centres = _layerCentres(depth);
  _Point at(int i, double cy) => _Point(face[i].x, face[i].y + cy);
  return [
    for (final cy in centres)
      _Shape([
        for (final i in front) at(i, cy),
        for (final i in front.reversed) at(i, cy + depth),
      ], line),
    _Shape([for (final i in back) at(i, centres.last)], line, closed: false),
  ];
}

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
    '${shape.closed ? ' Z' : ''}';

String _svg(List<_Shape> shapes) {
  final defs = <String>[];
  final paths = <String>[];
  for (final shape in shapes) {
    final d = _pathData(shape);
    switch (shape.paint) {
      case _Solid(:final color):
        paths.add('  <path d="$d" fill="${_hex(color)}"/>');
      case _Line(:final width):
        paths.add(
          '  <path d="$d" fill="none" stroke="currentColor" stroke-width="${_num(width)}" '
          'stroke-linejoin="round" stroke-linecap="round"/>',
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
      case _Line(:final width):
        paths.add(
          '    <path android:pathData="$d" android:strokeColor="#FFFFFF" android:strokeWidth="${_num(width)}"\n'
          '        android:strokeLineJoin="round" android:strokeLineCap="round" />',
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

/// Draws [shapes] onto a transparent [size] square. Coverage is exact
/// across each pixel and sampled at 4 heights within it.
img.Image _rasterize(List<_Shape> shapes, int size) {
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
        var (left, right) = (double.infinity, double.negativeInfinity);
        for (var i = 0; i < pts.length; i++) {
          final (a, b) = (pts[i], pts[(i + 1) % pts.length]);
          if ((a.y <= sy && sy < b.y) || (b.y <= sy && sy < a.y)) {
            final x = a.x + (sy - a.y) / (b.y - a.y) * (b.x - a.x);
            left = min(left, x);
            right = max(right, x);
          }
        }
        if (left >= right) continue;
        final from = max(0, left.floor()), to = min(size, right.ceil());
        for (var x = from; x < to; x++) {
          final overlap = min(x + 1.0, right) - max(x.toDouble(), left);
          if (overlap > 0) coverage[x] += overlap / rows;
        }
        lo = min(lo, from);
        hi = max(hi, to);
      }
      for (var x = lo; x < hi; x++) {
        final cover = coverage[x];
        if (cover <= 0) continue;
        final color = switch (shape.paint) {
          _Solid(:final color) => color,
          _Gradient g => _gradientAt(g, x + 0.5, y + 0.5),
          _Line() => throw UnsupportedError('lines are only drawn as vectors'),
        };
        final a = min(1.0, cover);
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
img.Image _png(int size, double fraction, {bool backdrop = false}) {
  final icon = _fit(_icon(depth: _depthFor(size)), size.toDouble(), fraction);
  return _rasterize([if (backdrop) _backdrop(size.toDouble()), ...icon], size);
}

/// The background gradient filling a [size] square, its line running at
/// [_backgroundAngle] (clockwise from up) and reaching the corners, as in CSS.
_Shape _backdrop(double size) {
  final a = _backgroundAngle * pi / 180;
  final (dx, dy) = (sin(a), -cos(a));
  final half = size * (dx.abs() + dy.abs()) / 2;
  final c = size / 2;
  return _Shape(
    [const _Point(0, 0), _Point(size, 0), _Point(size, size), _Point(0, size)],
    _Gradient(
      _Point(c - dx * half, c - dy * half),
      _Point(c + dx * half, c + dy * half),
      _backgroundFrom,
      _backgroundTo,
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

void main() {
  stdout.writeln('Writing icons:');

  // Reference drawings, for docs and anywhere else an SVG fits.
  _write('assets/icon/stash.svg', _svg(_fit(_icon(depth: _depth), 256, 0.9)));
  _write(
    'assets/icon/stash-monochrome.svg',
    _svg(_fit(_outline(depth: _depth), 256, 0.86)),
  );

  // Android: an adaptive icon. The foreground sits in the 66dp safe zone of
  // its 108dp canvas, since launchers may mask it to a circle. The monochrome
  // layer is a line drawing, which the system tints with the theme colour.
  const res = 'android/app/src/main/res';
  _write(
    '$res/drawable/ic_launcher_foreground.xml',
    _vectorDrawable(_fitCircle(_icon(depth: _depth), 108, 32)),
  );
  _write(
    '$res/drawable/ic_launcher_monochrome.xml',
    _vectorDrawable(_fitCircle(_outline(depth: _depth), 108, 30)),
  );
  _write(
    '$res/drawable/ic_launcher_background.xml',
    _vectorDrawable([_backdrop(108)]),
  );
  _write('$res/mipmap-anydpi-v26/ic_launcher.xml', '''
<?xml version="1.0" encoding="utf-8"?>
<!-- Generated by app/tool/icons/generate.dart. Do not edit; run `just gen-icons`. -->
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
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
      '$res/mipmap-$density/ic_launcher.png',
      img.encodePng(_png(size, 0.9)),
    );
  }

  // Windows: one .ico with every size Explorer and the taskbar ask for.
  _write(
    'windows/runner/resources/app_icon.ico',
    img.IcoEncoder().encodeImages([
      for (final size in [16, 24, 32, 48, 64, 128, 256]) _png(size, 0.94),
    ]),
  );

  // Linux: loaded at runtime by linux/runner/my_application.cc.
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
