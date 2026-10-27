import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import 'design.dart' as design;

/// Draws the app icon, as tool/icons/generate.dart does, in any colour: for
/// the system accent, which has no pre-made icon.
class AppIconPainter extends CustomPainter {
  /// The colour whose hue the icon takes, as `design.IconTint.of` reads it.
  final Color color;

  /// How much of the square the icon's widest extent covers.
  final double fraction;

  const AppIconPainter(this.color, {this.fraction = 0.9});

  @override
  void paint(Canvas canvas, Size size) {
    final side = size.shortestSide;
    final shapes = design.fit(
      design.icon(
        depth: design.depthFor(side.round()),
        tint: design.IconTint.of(color.toARGB32()),
      ),
      side,
      fraction,
    );
    for (final shape in shapes) {
      final path = Path()
        ..addPolygon([for (final p in shape.points) Offset(p.x, p.y)], true);
      final paint = Paint()..isAntiAlias = true;
      switch (shape.paint) {
        case design.Solid(:final color):
          paint.color = Color(0xFF000000 | color);
        case design.Gradient(:final start, :final end, :final from, :final to):
          paint.shader = ui.Gradient.linear(
            Offset(start.x, start.y),
            Offset(end.x, end.y),
            [Color(0xFF000000 | from), Color(0xFF000000 | to)],
          );
        case design.Ink():
          throw UnsupportedError('the full-colour icon has no ink');
      }
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(AppIconPainter old) =>
      old.color != color || old.fraction != fraction;
}

/// The icon in [color] as a [size] pixel PNG.
Future<Uint8List> renderAppIconPng(
  Color color,
  int size, {
  double fraction = 0.9,
}) async {
  final recorder = ui.PictureRecorder();
  final dimension = Size.square(size.toDouble());
  AppIconPainter(color, fraction: fraction).paint(Canvas(recorder), dimension);
  final picture = recorder.endRecording();
  final image = await picture.toImage(size, size);
  picture.dispose();
  final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
  image.dispose();
  return bytes!.buffer.asUint8List();
}

/// A Windows .ico holding [pngs], each a square PNG of its listed size. PNG
/// entries need Windows Vista or later.
Uint8List icoFromPngs(List<(int, Uint8List)> pngs) {
  const headerSize = 6, entrySize = 16;
  final length =
      headerSize +
      entrySize * pngs.length +
      pngs.fold<int>(0, (sum, png) => sum + png.$2.length);
  final out = ByteData(length);
  out
    ..setUint16(0, 0, Endian.little)
    ..setUint16(2, 1, Endian.little) // 1: icon
    ..setUint16(4, pngs.length, Endian.little);
  var offset = headerSize + entrySize * pngs.length;
  for (final (i, (size, png)) in pngs.indexed) {
    final entry = headerSize + entrySize * i;
    out
      // 0 stands for 256.
      ..setUint8(entry, size >= 256 ? 0 : size)
      ..setUint8(entry + 1, size >= 256 ? 0 : size)
      ..setUint16(entry + 4, 1, Endian.little) // colour planes
      ..setUint16(entry + 6, 32, Endian.little) // bits per pixel
      ..setUint32(entry + 8, png.length, Endian.little)
      ..setUint32(entry + 12, offset, Endian.little);
    out.buffer.asUint8List().setRange(offset, offset + png.length, png);
    offset += png.length;
  }
  return out.buffer.asUint8List();
}
