import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/byte_lru.dart';

Uint8List _buf(int size) => Uint8List(size);

void main() {
  test('evicts the least recently used once over budget', () {
    final cache = ByteLru(10);
    cache['a'] = _buf(4);
    cache['b'] = _buf(4);
    expect(cache['a'], isNotNull); // a is now newer than b
    cache['c'] = _buf(4);
    expect(cache['b'], isNull);
    expect(cache['a'], isNotNull);
    expect(cache['c'], isNotNull);
    expect(cache.bytes, 8);
  });

  test('a buffer larger than the budget is not kept', () {
    final cache = ByteLru(10);
    cache['a'] = _buf(4);
    cache['big'] = _buf(11);
    expect(cache['big'], isNull);
    expect(cache['a'], isNotNull);
  });

  test('replacing a key updates the byte count', () {
    final cache = ByteLru(10);
    cache['a'] = _buf(4);
    cache['a'] = _buf(6);
    expect(cache.bytes, 6);
    expect(cache.length, 1);
    cache.remove('a');
    expect(cache.bytes, 0);
  });
}
