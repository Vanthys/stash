import 'dart:convert';
import 'dart:typed_data';

/// Map key for an item or device id.
String idKey(Uint8List id) => base64Encode(id);

bool bytesEqual(Uint8List a, Uint8List b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
