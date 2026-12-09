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

  test('reads the settings a relay reports', () async {
    final client = _relayReplying(
      200,
      jsonEncode({
        'status': 'ok',
        'version': '0.2.0',
        'protocol': 3,
        'mailbox_retention_secs': 604800,
        'blob_retention_secs': 129600,
        'mailbox_persistent': true,
        'max_blob_bytes': 104857600,
        'max_message_bytes': 1048576,
        'max_mailbox_messages': 256,
      }),
    );
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      client: client,
    );
    final settings = health!.settings!;
    expect(settings.mailboxRetention, const Duration(days: 7));
    expect(settings.blobRetention, const Duration(hours: 36));
    expect(settings.mailboxPersistent, isTrue);
    expect(settings.maxBlobBytes, 104857600);
    expect(settings.maxMessageBytes, 1048576);
    expect(settings.maxMailboxMessages, 256);
  });

  test('a relay that reports no settings has none', () async {
    final client = _relayReplying(
      200,
      jsonEncode({'status': 'ok', 'version': '0.1.0', 'protocol': 2}),
    );
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      client: client,
    );
    expect(health?.settings, isNull);
  });

  test('sends the token and reads whether the relay accepts it', () async {
    String? sent;
    final client = MockClient((request) async {
      sent = request.headers['authorization'];
      return http.Response(
        jsonEncode({
          'status': 'ok',
          'version': '0.3.0',
          'protocol': 3,
          'private': true,
          'access': false,
        }),
        200,
      );
    });
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      token: 'ab12',
      client: client,
    );
    expect(sent, 'Bearer ab12');
    expect(health?.private, isTrue);
    expect(health?.access, isFalse);
    expect(
      health?.passphraseProblem(hasPassphrase: true),
      "The relay doesn't accept this passphrase.",
    );
  });

  test('a private relay without a passphrase needs one', () async {
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      client: _relayReplying(
        200,
        jsonEncode({
          'status': 'ok',
          'version': '0.3.0',
          'protocol': 3,
          'private': true,
        }),
      ),
    );
    expect(
      health?.passphraseProblem(hasPassphrase: false),
      'This relay needs a passphrase.',
    );
  });

  test('an older relay that reports no access has no problem', () async {
    final health = await fetchRelayHealth(
      'https://relay.example.com',
      token: 'ab12',
      client: _relayReplying(
        200,
        jsonEncode({'status': 'ok', 'version': '0.2.0', 'protocol': 3}),
      ),
    );
    expect(health?.access, isNull);
    expect(health?.passphraseProblem(hasPassphrase: true), isNull);
  });

  test('retention reads in its largest whole unit', () {
    expect(formatRetention(const Duration(days: 7)), '7 days');
    expect(formatRetention(const Duration(days: 1)), '1 day');
    expect(formatRetention(const Duration(hours: 36)), '36 hours');
    expect(formatRetention(const Duration(seconds: 90)), '90 seconds');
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
