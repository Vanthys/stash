import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:stash/src/core/services/relay_health.dart';

http.Client _relayReplying(int status, [String body = '']) =>
    MockClient((request) async => http.Response(body, status));

void main() {
  test('reads the relay and protocol versions from /health', () async {
    final client = _relayReplying(
      200,
      jsonEncode({'status': 'ok', 'version': '0.1.0', 'protocol': 2}),
    );
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      client: client,
    );
    expect(health?.version, '0.1.0');
    expect(health?.protocol, 2);
  });

  test(
    'a 404 means an older relay without the endpoint, not an error',
    () async {
      expect(
        await fetchRelayHealth(
          'https://relay.example.com',
          client: _relayReplying(404),
        ),
        isNull,
      );
    },
  );

  test('any other status throws', () async {
    await expectLater(
      fetchRelayHealth(
        'https://relay.example.com',
        client: _relayReplying(502),
      ),
      throwsA(isA<http.ClientException>()),
    );
  });

  test('the relay name drops the scheme, path and trailing slash', () {
    expect(relayDisplayName('https://relay.example.com/'), 'relay.example.com');
    expect(relayDisplayName('http://10.0.0.5:7420'), '10.0.0.5:7420');
  });
}
