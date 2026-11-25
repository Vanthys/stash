import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/update_checker.dart';

const _key = 'release-key';

/// Stands in for the Rust check: a signature is valid when it is "ok".
String _open(String manifest, String signature, String publicKey) {
  if (signature != 'ok' || publicKey != _key) {
    throw const UpdateCheckException('bad signature');
  }
  return utf8.decode(base64.decode(manifest));
}

String _latest(Map<String, Object?> manifest, {String signature = 'ok'}) =>
    jsonEncode({
      'manifest': base64.encode(utf8.encode(jsonEncode(manifest))),
      'signature': signature,
    });

Map<String, Object?> _manifest({
  String channel = 'stable',
  int build = 20,
  String platform = 'windows-x64',
}) => {
  'channel': channel,
  'platforms': {
    platform: {
      'version': '0.3.0',
      'build': build,
      'protocol': 6,
      'date': '2026-11-26',
      'notes': '### Features\n\n* a thing',
      'url': 'files/stash-0.3.0-$build-windows-x64.zip',
      'sha256': 'ab',
      'size': 1024,
    },
  },
};

UpdateChecker _checker(
  String body, {
  int status = 200,
  int installed = 10,
  String baseUrl = 'https://updates.example.com',
  List<Uri>? requests,
}) => UpdateChecker(
  baseUrl: baseUrl,
  publicKey: _key,
  platform: 'windows-x64',
  openManifest: _open,
  installedBuild: () async => installed,
  client: MockClient((request) async {
    requests?.add(request.url);
    return http.Response(body, status);
  }),
);

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('a newer build for this platform is available', () async {
    final requests = <Uri>[];
    final checker = _checker(_latest(_manifest()), requests: requests);
    await checker.check();
    expect(
      requests.single.toString(),
      'https://updates.example.com/stable/latest.json',
    );
    expect(checker.error, isNull);
    final update = checker.available!;
    expect(update.version, '0.3.0');
    expect(update.build, 20);
    expect(
      update.url.toString(),
      'https://updates.example.com/files/stash-0.3.0-20-windows-x64.zip',
    );
    expect(checker.showBanner, isTrue);
    expect(checker.lastChecked, isNotNull);
  });

  test('the same or an older build is not', () async {
    final same = _checker(_latest(_manifest(build: 10)));
    await same.check();
    expect(same.available, isNull);
    expect(same.error, isNull);
    final older = _checker(_latest(_manifest(build: 5)));
    await older.check();
    expect(older.available, isNull);
  });

  test('no entry for this platform means no update', () async {
    final checker = _checker(_latest(_manifest(platform: 'android')));
    await checker.check();
    expect(checker.available, isNull);
    expect(checker.error, isNull);
  });

  test('a bad signature is an error, not an update', () async {
    final checker = _checker(_latest(_manifest(), signature: 'forged'));
    await checker.check();
    expect(checker.available, isNull);
    expect(checker.error, 'bad signature');
  });

  test('a manifest for another channel is an error', () async {
    final checker = _checker(_latest(_manifest(channel: 'dev')));
    await checker.check();
    expect(checker.available, isNull);
    expect(checker.error, contains('dev'));
  });

  test('server errors and garbage are errors', () async {
    final missing = _checker('', status: 404);
    await missing.check();
    expect(missing.error, contains('404'));
    final garbage = _checker('<html>');
    await garbage.check();
    expect(garbage.error, contains('not a manifest'));
  });

  test('without an update server it never checks', () async {
    final requests = <Uri>[];
    final checker = _checker(
      _latest(_manifest()),
      baseUrl: '',
      requests: requests,
    );
    expect(checker.enabled, isFalse);
    await checker.check();
    expect(requests, isEmpty);
    expect(checker.available, isNull);
  });

  test('closing the banner hides it until a newer build', () async {
    final checker = _checker(_latest(_manifest()));
    await checker.check();
    await checker.dismiss();
    expect(checker.showBanner, isFalse);
    expect(checker.available, isNotNull);

    final newer = _checker(_latest(_manifest(build: 21)));
    await newer.load();
    await newer.check();
    expect(newer.showBanner, isTrue);
  });

  test('switching channel checks that channel', () async {
    final requests = <Uri>[];
    final checker = _checker(
      _latest(_manifest(channel: 'dev')),
      requests: requests,
    );
    await checker.setChannel(UpdateChannel.dev);
    expect(requests.last.path, '/dev/latest.json');
    expect(checker.available, isNotNull);
    final prefs = await SharedPreferences.getInstance();
    expect(prefs.getString('stash.update_channel'), 'dev');
  });
}
