import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:stash/src/core/services/identity_store.dart';

class _MapSecrets implements SecretStore {
  final values = <String, String>{};
  var reads = 0;

  /// How many of the next calls throw, as when a password prompt is
  /// dismissed.
  var failReads = 0;
  var failWrites = 0;
  var failDeletes = 0;

  @override
  Future<String?> read(String key) async {
    reads++;
    if (failReads > 0) {
      failReads--;
      throw Exception('read failed');
    }
    return values[key];
  }

  @override
  Future<void> write(String key, String value) async {
    if (failWrites > 0) {
      failWrites--;
      throw Exception('write failed');
    }
    values[key] = value;
  }

  @override
  Future<void> delete(String key) async {
    if (failDeletes > 0) {
      failDeletes--;
      throw Exception('delete failed');
    }
    values.remove(key);
  }
}

StoredIdentity _identity(int seed) => StoredIdentity(
  Uint8List.fromList(List.filled(32, seed)),
  Uint8List.fromList(List.filled(32, seed + 1)),
);

void main() {
  late Directory support;
  late _MapSecrets secrets;
  late IdentityStore store;

  setUp(() async {
    SharedPreferences.setMockInitialValues({});
    support = await Directory.systemTemp.createTemp('stash_identity_test');
    secrets = _MapSecrets();
    store = IdentityStore(secrets: secrets, supportDir: () async => support);
  });

  tearDown(() => support.delete(recursive: true));

  /// A stash in the active slot, with a file to show its data survives.
  Future<File> existingStash() async {
    final active = await store.active();
    await active.save(_identity(1));
    final file = File('${await active.dataDir()}/items.sqlite3');
    await file.writeAsString('old stash');
    return file;
  }

  test('the first slot reads the keys older versions wrote', () async {
    await (await store.active()).save(_identity(1));
    expect(secrets.values.keys, contains('stash.identity.ed25519_seed'));
    expect(secrets.values.keys, contains('stash.identity.x25519_secret'));
  });

  test('a join attempt leaves the existing stash alone', () async {
    final oldFile = await existingStash();
    final join = await store.startJoin();
    await join.save(_identity(5));
    await join.dataDir();

    final active = await store.active();
    expect(join.name, isNot(active.name));
    expect((await active.read())!.ed25519Seed, _identity(1).ed25519Seed);
    expect(await oldFile.readAsString(), 'old stash');
    expect((await store.joining())?.name, join.name);
  });

  test('cancelling a join keeps the existing stash', () async {
    final oldFile = await existingStash();
    final join = await store.startJoin();
    await join.save(_identity(5));
    final joinDir = Directory(await join.dataDir());

    await store.cancelJoin();

    expect(await store.joining(), isNull);
    expect(await join.read(), isNull);
    expect(await joinDir.exists(), isFalse);
    expect(
      (await (await store.active()).read())!.ed25519Seed,
      _identity(1).ed25519Seed,
    );
    expect(await oldFile.exists(), isTrue);
  });

  test(
    'committing a join makes it the stash and deletes the old one',
    () async {
      final oldFile = await existingStash();
      final old = await store.active();
      final join = await store.startJoin();
      await join.save(_identity(5));
      await join.dataDir();

      await store.commitJoin();

      final active = await store.active();
      expect(active.name, join.name);
      expect((await active.read())!.ed25519Seed, _identity(5).ed25519Seed);
      expect(await store.joining(), isNull);
      expect(await old.read(), isNull);
      expect(await oldFile.exists(), isFalse);
    },
  );

  test('a join after a committed one uses the other slot again', () async {
    await existingStash();
    await store.startJoin();
    await store.commitJoin();

    final next = await store.startJoin();
    expect(next.name, isNot((await store.active()).name));
  });

  test('recovering finishes a commit that a crash interrupted', () async {
    await existingStash();
    final old = await store.active();
    final join = await store.startJoin();
    await join.save(_identity(5));
    // The switch happened, the cleanup didn't.
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString('stash.data_dir_name', join.name);

    await store.recover();

    expect((await store.active()).name, join.name);
    expect(await store.joining(), isNull);
    expect(await old.read(), isNull);
    expect(await old.isOccupied(), isFalse);
  });

  test('recovering keeps a join that is still in progress', () async {
    await existingStash();
    final join = await store.startJoin();
    await join.save(_identity(5));

    await store.recover();

    expect((await store.joining())?.name, join.name);
    expect(await join.read(), isNotNull);
  });

  test('a reset clears both slots, nicknames and the active slot', () async {
    await existingStash();
    final join = await store.startJoin();
    await join.save(_identity(5));
    await store.commitJoin();
    await store.saveDeviceNickname('abc', 'Phone');
    // Left in the inactive slot, e.g. by a wipe that failed.
    final leftover = File('${support.path}/stash/items.sqlite3');
    await leftover.create(recursive: true);

    await store.reset();

    expect((await store.active()).name, 'stash');
    expect(await join.read(), isNull);
    expect(await leftover.exists(), isFalse);
    expect(await store.allDeviceNicknames(), isEmpty);
  });

  group('MacSecretStore', () {
    late _MapSecrets legacy;
    MacSecretStore mac() => MacSecretStore(secrets, legacy);

    setUp(() => legacy = _MapSecrets());

    test('moves older items into one and deletes them', () async {
      legacy.values['stash.storage_key'] = 'key';
      final store = mac();
      expect(await store.read('stash.storage_key'), 'key');
      expect(await store.read('stash.relay_url'), isNull);
      await pumpEventQueue();
      expect(secrets.values.keys, [MacSecretStore.itemKey]);
      expect(legacy.values, isEmpty);
    });

    test('reads the keychain once', () async {
      final store = mac();
      await store.write('a', '1');
      final before = secrets.reads;
      for (var i = 0; i < 5; i++) {
        await store.read('a');
      }
      expect(secrets.reads, before);
    });

    test('keeps writes and deletes across restarts', () async {
      final store = mac();
      await Future.wait([store.write('a', '1'), store.write('b', '2')]);
      await store.delete('a');
      final again = mac();
      expect(await again.read('a'), isNull);
      expect(await again.read('b'), '2');
    });

    test('tries again after a dismissed prompt', () async {
      legacy
        ..values['stash.storage_key'] = 'key'
        ..failReads = 1;
      final store = mac();
      await expectLater(store.read('stash.storage_key'), throwsException);
      expect(secrets.values, isEmpty);
      expect(await store.read('stash.storage_key'), 'key');
    });

    test('a failed save changes nothing and the next one works', () async {
      final store = mac();
      await store.write('a', '1');
      secrets.failWrites = 1;
      await expectLater(store.write('a', '2'), throwsException);
      expect(await store.read('a'), '1');
      expect(await mac().read('a'), '1');
      await store.write('a', '3');
      expect(await mac().read('a'), '3');
    });

    test('an older item that fails to delete goes next launch', () async {
      legacy
        ..values['stash.storage_key'] = 'key'
        ..failDeletes = 1;
      expect(await mac().read('stash.storage_key'), 'key');
      await pumpEventQueue();
      expect(legacy.values, contains('stash.storage_key'));
      expect(await mac().read('stash.storage_key'), 'key');
      await pumpEventQueue();
      expect(legacy.values, isEmpty);
    });

    test('a reset deletes an older item left over', () async {
      legacy
        ..values['stash.storage_key'] = 'key'
        ..failDeletes = 1;
      final store = mac();
      await store.read('stash.storage_key');
      await pumpEventQueue();
      expect(legacy.values, contains('stash.storage_key'));
      await IdentityStore(
        secrets: store,
        supportDir: () async => support,
      ).reset();
      expect(legacy.values, isEmpty);
      expect(await mac().read('stash.storage_key'), isNull);
    });
  });
}
