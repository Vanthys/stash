import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

class StoredIdentity {
  final Uint8List ed25519Seed;
  final Uint8List x25519Secret;

  const StoredIdentity(this.ed25519Seed, this.x25519Secret);
}

class IdentityStore {
  static const _seedKey = 'stash.identity.ed25519_seed';
  static const _secretKey = 'stash.identity.x25519_secret';

  final _secure = const FlutterSecureStorage();

  /// Null on first launch.
  Future<StoredIdentity?> read() async {
    final seedB64 = await _secure.read(key: _seedKey);
    final secretB64 = await _secure.read(key: _secretKey);
    if (seedB64 == null || secretB64 == null) return null;
    return StoredIdentity(base64Decode(seedB64), base64Decode(secretB64));
  }

  Future<void> save(StoredIdentity identity) async {
    await _secure.write(
      key: _seedKey,
      value: base64Encode(identity.ed25519Seed),
    );
    await _secure.write(
      key: _secretKey,
      value: base64Encode(identity.x25519Secret),
    );
  }

  /// Leaves the data directory alone.
  Future<void> clear() async {
    await _secure.delete(key: _seedKey);
    await _secure.delete(key: _secretKey);
  }

  /// Wipes secrets, relay config and stash files, but not app preferences.
  /// Secrets go first so a failed file delete still lands on onboarding.
  Future<void> wipeAll() async {
    await clear();
    await _secure.delete(key: _storageKeyKey);
    await _secure.delete(key: _relayUrlKey);
    await _secure.delete(key: _relayPassphraseKey);
    final dir = Directory(await dataDir());
    if (await dir.exists()) await dir.delete(recursive: true);
  }

  static const _stashFiles = [
    'items.sqlite3',
    'membership.sqlite3',
    'epoch.sqlite3',
  ];

  /// A dedicated subdirectory, because on Linux/Windows shared preferences
  /// live in the support dir itself and must survive a wipe. Older installs
  /// kept stash files directly in the support dir; they are moved here once.
  Future<String> dataDir() async {
    final support = await getApplicationSupportDirectory();
    final dir = Directory('${support.path}${Platform.pathSeparator}stash');
    if (!await dir.exists()) {
      await dir.create(recursive: true);
      await _migrateLegacyLayout(support, dir);
    }
    return dir.path;
  }

  Future<void> _migrateLegacyLayout(Directory support, Directory target) async {
    String join(Directory d, String name) =>
        '${d.path}${Platform.pathSeparator}$name';
    for (final name in _stashFiles) {
      // Sidecars must move too or committed data can be lost.
      for (final suffix in ['', '-wal', '-shm', '-journal']) {
        final file = File(join(support, '$name$suffix'));
        if (await file.exists()) {
          await file.rename(join(target, '$name$suffix'));
        }
      }
    }
    final blobs = Directory(join(support, 'blobs'));
    if (await blobs.exists()) await blobs.rename(join(target, 'blobs'));
  }

  Future<bool> _hasStashData() async {
    final dir = await dataDir();
    return File('$dir${Platform.pathSeparator}${_stashFiles.first}').exists();
  }

  static const _storageKeyKey = 'stash.storage_key';

  /// Local-only key for encryption at rest. Throws instead of minting a new
  /// key when data already exists, since that data would become unreadable.
  Future<List<int>> storageKey() async {
    final existing = await _secure.read(key: _storageKeyKey);
    if (existing != null) return base64Decode(existing);
    if (await _hasStashData()) {
      throw StateError(
        'The key that encrypts this device\'s local data is missing from the system keyring, '
        'so the existing local data can\'t be opened.',
      );
    }

    final rng = Random.secure();
    final key = Uint8List.fromList(List.generate(32, (_) => rng.nextInt(256)));
    await _secure.write(key: _storageKeyKey, value: base64Encode(key));
    return key;
  }

  static const _relayUrlKey = 'stash.relay_url';
  static const _relayPassphraseKey = 'stash.relay_passphrase';

  /// Null means no relay. No default.
  Future<String?> relayUrl() => _secure.read(key: _relayUrlKey);

  Future<void> saveRelayUrl(String? url) {
    if (url == null || url.isEmpty) {
      return _secure.delete(key: _relayUrlKey);
    }
    return _secure.write(key: _relayUrlKey, value: url);
  }

  /// Null means a public relay. Kept local, never synced.
  Future<String?> relayPassphrase() => _secure.read(key: _relayPassphraseKey);

  Future<void> saveRelayPassphrase(String? passphrase) {
    if (passphrase == null || passphrase.isEmpty) {
      return _secure.delete(key: _relayPassphraseKey);
    }
    return _secure.write(key: _relayPassphraseKey, value: passphrase);
  }

  // Local-only labels, not secret.
  static const _nicknamePrefix = 'stash.device_nickname.';

  Future<String?> deviceNickname(Uint8List deviceId) async {
    final prefs = await SharedPreferences.getInstance();
    return prefs.getString('$_nicknamePrefix${base64Encode(deviceId)}');
  }

  Future<void> saveDeviceNickname(Uint8List deviceId, String? nickname) async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_nicknamePrefix${base64Encode(deviceId)}';
    if (nickname == null || nickname.trim().isEmpty) {
      await prefs.remove(key);
    } else {
      await prefs.setString(key, nickname.trim());
    }
  }

  /// Keyed by base64 device id.
  Future<Map<String, String>> allDeviceNicknames() async {
    final prefs = await SharedPreferences.getInstance();
    final result = <String, String>{};
    for (final key in prefs.getKeys()) {
      if (!key.startsWith(_nicknamePrefix)) continue;
      final value = prefs.getString(key);
      if (value != null) result[key.substring(_nicknamePrefix.length)] = value;
    }
    return result;
  }
}
