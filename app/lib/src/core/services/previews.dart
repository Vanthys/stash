import 'dart:math';
import 'dart:ui' as ui;

import 'package:fc_native_video_thumbnail/fc_native_video_thumbnail.dart';
import 'package:flutter/foundation.dart';

import '../../rust_api.dart';
import '../utils/svg.dart';

/// ThumbHash only keeps this much detail.
const _maxSide = 100;

/// A ThumbHash for an image or video file, stored with the attachment so
/// peers can show a blurred preview before the file arrives. Null for other
/// files or when decoding fails. Videos need a `path`.
/// Whether [computePreview] needs the file's bytes. Other kinds aren't read
/// into memory, so a large video isn't.
bool previewNeedsBytes(String mimeType) => mimeType.startsWith('image/');

/// [bytes] is needed for images only, which [needsBytes] says; a video is
/// read from [path].
Future<Uint8List?> computePreview({
  required String mimeType,
  Uint8List? bytes,
  String? path,
}) async {
  try {
    if (bytes == null) {
      if (!mimeType.startsWith('video/') || path == null || kIsWeb) return null;
    } else if (isSvg(mimeType)) {
      final image = await rasterizeSvg(bytes, _maxSide);
      try {
        return await _hash(image);
      } finally {
        image.dispose();
      }
    }
    if (bytes != null && mimeType.startsWith('image/')) {
      return await _hashEncoded(bytes);
    }
    if (mimeType.startsWith('video/') && path != null && !kIsWeb) {
      final frame = await FcNativeVideoThumbnail().saveThumbnailToBytes(
        srcFile: path,
        width: _maxSide,
        height: _maxSide,
        quality: 80,
      );
      if (frame != null) return await _hashEncoded(frame);
    }
  } catch (e) {
    debugPrint('computePreview: $e');
  }
  return null;
}

/// Decodes straight to at most 100px, without a full-size frame.
Future<Uint8List> _hashEncoded(Uint8List bytes) async {
  final buffer = await ui.ImmutableBuffer.fromUint8List(bytes);
  final descriptor = await ui.ImageDescriptor.encoded(buffer);
  final scale = min(1.0, _maxSide / max(descriptor.width, descriptor.height));
  final codec = await descriptor.instantiateCodec(
    targetWidth: max(1, (descriptor.width * scale).round()),
    targetHeight: max(1, (descriptor.height * scale).round()),
  );
  final frame = await codec.getNextFrame();
  try {
    return await _hash(frame.image);
  } finally {
    frame.image.dispose();
    codec.dispose();
    descriptor.dispose();
    buffer.dispose();
  }
}

Future<Uint8List> _hash(ui.Image image) async {
  final rgba = await image.toByteData(
    format: ui.ImageByteFormat.rawStraightRgba,
  );
  return thumbhashEncode(
    rgba: rgba!.buffer.asUint8List(),
    width: image.width,
    height: image.height,
  );
}

final Map<String, Future<Uint8List>> _rendered = {};

/// The ThumbHash as an image for `Image.memory`. Cached, since cards rebuild often.
Future<Uint8List> renderPreview(Uint8List hash) => _rendered.putIfAbsent(
  String.fromCharCodes(hash),
  () => thumbhashToImage(hash: hash),
);
