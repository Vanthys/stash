import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';

import 'package:stash/src/core/utils/looks_like_url.dart';
import 'package:stash/src/features/pairing/pair_envelope.dart';

void main() {
  final bytes = Uint8List.fromList(List.generate(200, (i) => i));

  test('response envelope round-trips bytes and relay settings', () {
    final encoded = PairEnvelope(
      kind: PairEnvelopeKind.response,
      bytes: bytes,
      relayUrl: 'https://relay.example.com',
      relayPassphrase: 'p&ss=word with spaces',
    ).encode();

    final parsed = PairEnvelope.tryParse(encoded)!;
    expect(parsed.kind, PairEnvelopeKind.response);
    expect(parsed.bytes, bytes);
    expect(parsed.relayUrl, 'https://relay.example.com');
    expect(parsed.relayPassphrase, 'p&ss=word with spaces');
    expect(parsed.carriesRelayInfo, isTrue);
  });

  test('request envelope with no relay carries relay info as absent', () {
    final parsed = PairEnvelope.tryParse(
      PairEnvelope(kind: PairEnvelopeKind.request, bytes: bytes).encode(),
    )!;
    expect(parsed.kind, PairEnvelopeKind.request);
    expect(parsed.relayUrl, isNull);
    expect(parsed.relayPassphrase, isNull);
    expect(parsed.carriesRelayInfo, isTrue);
  });

  test('legacy plain base64 still parses, with relay info unknown', () {
    final parsed = PairEnvelope.tryParse('  ${base64Encode(bytes)}\n')!;
    expect(parsed.bytes, bytes);
    expect(parsed.kind, isNull);
    expect(parsed.carriesRelayInfo, isFalse);
    expect(PairEnvelope.tryParse(parsed.encode())!.bytes, bytes);
  });

  test('garbage is rejected', () {
    expect(PairEnvelope.tryParse('hello world'), isNull);
    expect(PairEnvelope.tryParse('stash-pair://bogus?d=AAAA'), isNull);
    expect(PairEnvelope.tryParse('stash-pair://request'), isNull);
  });

  test('relay URL / passphrase normalization', () {
    expect(
      normalizeRelayUrl('  https://relay.example.com/// '),
      'https://relay.example.com',
    );
    expect(normalizeRelayUrl('   '), isNull);
    expect(normalizeRelayUrl(null), isNull);
    expect(normalizeRelayPassphrase(' secret \n'), 'secret');
    expect(normalizeRelayPassphrase(''), isNull);
  });
}
