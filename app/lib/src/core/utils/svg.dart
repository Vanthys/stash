import 'dart:math';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter_svg/flutter_svg.dart';

/// dart:ui can't decode SVG, so these are drawn with flutter_svg instead.
bool isSvg(String mimeType) => mimeType == 'image/svg+xml';

/// Draws an SVG with its longer side [maxSide] pixels. Throws for an SVG
/// that doesn't parse or has no size.
Future<ui.Image> rasterizeSvg(Uint8List bytes, int maxSide) async {
  final info = await vg.loadPicture(SvgBytesLoader(bytes), null);
  try {
    final size = info.size;
    if (size.isEmpty) throw const FormatException('SVG has no size');
    final scale = maxSide / max(size.width, size.height);
    final recorder = ui.PictureRecorder();
    ui.Canvas(recorder)
      ..scale(scale)
      ..drawPicture(info.picture);
    final picture = recorder.endRecording();
    try {
      return await picture.toImage(
        max(1, (size.width * scale).round()),
        max(1, (size.height * scale).round()),
      );
    } finally {
      picture.dispose();
    }
  } finally {
    info.picture.dispose();
  }
}
