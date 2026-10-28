import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/services/nearby_model.dart';

void main() {
  test('a pairing code shows as two groups of three digits', () {
    expect(formatPairingCode(123456), '123 456');
  });

  test('a short pairing code keeps its leading zeros', () {
    expect(formatPairingCode(42), '000 042');
  });
}
