import 'dart:async';
import 'dart:convert';
import 'dart:io';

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
  bool packaged = false,
  List<Uri>? requests,
}) => UpdateChecker(
  baseUrl: baseUrl,
  packaged: packaged,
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

  test(
    'a higher build with older code than the installed one is not',
    () async {
      final manifest = _manifest(build: 20);
      final platforms = manifest['platforms'] as Map<String, Object?>;
      (platforms['windows-x64'] as Map<String, Object?>)['older_than'] = [
        10,
        12,
      ];
      final behind = _checker(_latest(manifest), installed: 12);
      await behind.check();
      expect(behind.available, isNull);
      expect(behind.error, isNull);
      final notListed = _checker(_latest(manifest), installed: 11);
      await notListed.check();
      expect(notListed.available?.build, 20);
    },
  );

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

  test('a package leaves updates to the package manager', () async {
    final requests = <Uri>[];
    final checker = _checker(
      _latest(_manifest()),
      packaged: true,
      requests: requests,
    );
    await checker.load();
    await checker.check();
    expect(requests, isEmpty);
    expect(checker.showBanner, isFalse);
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

  test('switching channel mid-check checks the new channel', () async {
    final requests = <String>[];
    final firstAnswer = Completer<void>();
    final checker = UpdateChecker(
      baseUrl: 'https://updates.example.com',
      publicKey: _key,
      platform: 'windows-x64',
      openManifest: _open,
      installedBuild: () async => 10,
      client: MockClient((request) async {
        final channel = request.url.pathSegments.first;
        requests.add(channel);
        if (channel == 'stable') await firstAnswer.future;
        return http.Response(
          _latest(
            _manifest(channel: channel, build: channel == 'dev' ? 30 : 20),
          ),
          200,
        );
      }),
    );
    final stable = checker.check();
    final switched = checker.setChannel(UpdateChannel.dev);
    firstAnswer.complete();
    await stable;
    await switched;
    expect(requests, ['stable', 'dev']);
    expect(checker.error, isNull);
    expect(checker.available!.build, 30);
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

  group('install', () {
    final package = List<int>.generate(1024, (i) => i % 256);

    UpdateChecker installer({
      List<int>? served,
      bool canInstall = true,
      List<(String, String, int)>? installed,
      String platform = 'windows-x64',
    }) => UpdateChecker(
      baseUrl: 'https://updates.example.com',
      publicKey: _key,
      platform: platform,
      openManifest: _open,
      installedBuild: () async => 10,
      canInstallHere: () => canInstall,
      installPackage: (path, sha256, size) async {
        installed?.add((
          File(path).readAsBytesSync().length.toString(),
          sha256,
          size,
        ));
        return [r'C:\Stash\stash.exe', '--after-update'];
      },
      client: MockClient((request) async {
        if (request.url.path.endsWith('latest.json')) {
          return http.Response(_latest(_manifest()), 200);
        }
        return http.Response.bytes(served ?? package, 200);
      }),
    );

    test('downloads the update and hands it to the installer', () async {
      final installed = <(String, String, int)>[];
      final checker = installer(installed: installed);
      await checker.check();
      expect(checker.canInstall, isTrue);
      final exe = await checker.install();
      expect(exe, [r'C:\Stash\stash.exe', '--after-update']);
      expect(installed.single, ('1024', 'ab', 1024));
      expect(checker.installError, isNull);
      expect(checker.installing, isFalse);
    });

    test('a download larger than the manifest says is refused', () async {
      final installed = <(String, String, int)>[];
      final checker = installer(
        served: List<int>.filled(2048, 0),
        installed: installed,
      );
      await checker.check();
      expect(await checker.install(), isNull);
      expect(checker.installError, contains('larger'));
      expect(installed, isEmpty);
    });

    test('a download that stalls fails instead of hanging', () async {
      final checker = UpdateChecker(
        baseUrl: 'https://updates.example.com',
        publicKey: _key,
        platform: 'windows-x64',
        openManifest: _open,
        installedBuild: () async => 10,
        canInstallHere: () => true,
        installPackage: (_, _, _) async => ['unused'],
        timeout: const Duration(milliseconds: 50),
        client: MockClient.streaming((request, _) async {
          if (request.url.path.endsWith('latest.json')) {
            final body = utf8.encode(_latest(_manifest()));
            return http.StreamedResponse(Stream.value(body), 200);
          }
          // Sends a little, then nothing more.
          final stalled = StreamController<List<int>>()..add([1, 2, 3]);
          return http.StreamedResponse(stalled.stream, 200);
        }),
      );
      await checker.check();
      expect(await checker.install(), isNull);
      expect(checker.installError, isNotNull);
      expect(checker.installing, isFalse);
    });

    test(
      'only desktop builds that can write to their folder install',
      () async {
        final readOnly = installer(canInstall: false);
        await readOnly.check();
        expect(readOnly.canInstall, isFalse);
        expect(await readOnly.install(), isNull);

        expect(installer(platform: 'linux-x64').canInstall, isTrue);
        expect(installer(platform: 'macos').canInstall, isTrue);
        expect(installer(platform: 'android').canInstall, isFalse);
      },
    );
  });
}
