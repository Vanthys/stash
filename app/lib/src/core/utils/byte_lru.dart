import 'dart:collection';
import 'dart:typed_data';

/// Byte buffers by key, evicting the least recently used once [maxBytes] is
/// exceeded. A buffer larger than [maxBytes] on its own isn't kept.
class ByteLru {
  ByteLru(this.maxBytes);

  final int maxBytes;
  final LinkedHashMap<String, Uint8List> _entries = LinkedHashMap();
  int _bytes = 0;

  int get bytes => _bytes;
  int get length => _entries.length;

  Uint8List? operator [](String key) {
    final value = _entries.remove(key);
    if (value != null) _entries[key] = value;
    return value;
  }

  void operator []=(String key, Uint8List value) {
    remove(key);
    if (value.lengthInBytes > maxBytes) return;
    _entries[key] = value;
    _bytes += value.lengthInBytes;
    while (_bytes > maxBytes) {
      remove(_entries.keys.first);
    }
  }

  void remove(String key) {
    final value = _entries.remove(key);
    if (value != null) _bytes -= value.lengthInBytes;
  }

  void clear() {
    _entries.clear();
    _bytes = 0;
  }
}
