import 'dart:typed_data';

/// An audio file's duration and waveform, as kept in the thumbnail cache in
/// place of an image: a version byte, the duration in ms as a little-endian
/// u32 (all ones when unknown), then one byte per bar.
class AudioWave {
  const AudioWave({required this.duration, required this.peaks});

  final Duration? duration;

  /// 0-255, the loudest at 255. Empty when the file can't be decoded.
  final Uint8List peaks;

  static const _version = 1;
  static const _unknown = 0xFFFFFFFF;

  Uint8List encode() {
    final ms = duration?.inMilliseconds;
    final out = ByteData(5 + peaks.length)
      ..setUint8(0, _version)
      ..setUint32(
        1,
        ms == null || ms >= _unknown ? _unknown : ms,
        Endian.little,
      );
    final bytes = out.buffer.asUint8List()
      ..setRange(5, 5 + peaks.length, peaks);
    return bytes;
  }

  /// Null for anything else, e.g. a format written by a later version.
  static AudioWave? decode(Uint8List bytes) {
    if (bytes.length < 5 || bytes[0] != _version) return null;
    final ms = ByteData.sublistView(bytes).getUint32(1, Endian.little);
    return AudioWave(
      duration: ms == _unknown ? null : Duration(milliseconds: ms),
      peaks: Uint8List.sublistView(bytes, 5),
    );
  }
}

/// `m:ss`, or `h:mm:ss` from an hour on.
String formatDuration(Duration duration) {
  final h = duration.inHours;
  final m = duration.inMinutes.remainder(60);
  final s = duration.inSeconds.remainder(60).toString().padLeft(2, '0');
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:$s' : '$m:$s';
}
