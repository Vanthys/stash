import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

class StoredIdentity {
  final Uint8List ed25519Seed;
  final Uint8List x25519Secret;

  const StoredIdentity(this.ed25519Seed, this.x25519Secret);
}

/// Where secrets live: the system keyring, or a map in tests.
abstract class SecretStore {
  Future<String?> read(String key);
  Future<void> write(String key, String value);
  Future<void> delete(String key);
}

class _Keyring implements SecretStore {
  const _Keyring();

  // macOS: the login keychain, which ties access to the app's signature, as
  // ours is self-signed. The default data protection keychain needs a Team ID
  // from a paid Apple account.
  static const _storage = FlutterSecureStorage(
    mOptions: MacOsOptions(usesDataProtectionKeychain: false),
  );

  @override
  Future<String?> read(String key) => _storage.read(key: key);

  @override
  Future<void> write(String key, String value) =>
      _storage.write(key: key, value: value);

  @override
  Future<void> delete(String key) async {
    try {
      await _storage.delete(key: key);
    } on PlatformException catch (e) {
      // On macOS the plugin also deletes iCloud-synced copies, which live in
      // the data protection keychain: without a Team ID that fails with
      // -34018, even when there is nothing to delete. Gone from the login
      // keychain is gone.
      if (!_missingEntitlement(e) || await _storage.read(key: key) != null) {
        rethrow;
      }
    }
  }

  static bool _missingEntitlement(PlatformException e) =>
      e.details == -34018 || e.code.contains('-34018');
}

/// The open stash and, while one is in progress, a join attempt, each in a
/// [StashSlot] of its own. A join only replaces the open stash once it
/// completes, by switching which slot is active: one preference write, so a
/// crash leaves either the old stash or the new one, never half of each.
class IdentityStore {
  IdentityStore({
    SecretStore? secrets,
    Future<Directory> Function()? supportDir,
  }) : _secrets = secrets ?? const _Keyring(),
       _supportDir = supportDir ?? getApplicationSupportDirectory;

  final SecretStore _secrets;
  final Future<Directory> Function() _supportDir;

  /// The slot names, which are also their directories. The first is where
  /// older installs keep everything.
  static const _slotNames = ['stash', 'stash-join'];
  static const _activeSlotKey = 'stash.data_dir_name';
  static const _joinSlotKey = 'stash.join_dir_name';

  StashSlot _slot(String name) => StashSlot._(_secrets, _supportDir, name);

  Future<String> _activeName() async {
    final prefs = await SharedPreferences.getInstance();
    final name = prefs.getString(_activeSlotKey);
    return _slotNames.contains(name) ? name! : _slotNames.first;
  }

  /// The open stash, or where a new one goes.
  Future<StashSlot> active() async => _slot(await _activeName());

  /// The join attempt in progress, if any.
  Future<StashSlot?> joining() async {
    final prefs = await SharedPreferences.getInstance();
    final name = prefs.getString(_joinSlotKey);
    if (name == null || name == await _activeName()) return null;
    return _slot(name);
  }

  /// An empty slot for a join attempt, next to the active one.
  Future<StashSlot> startJoin() async {
    final active = await _activeName();
    final name = _slotNames.firstWhere((n) => n != active);
    final slot = _slot(name);
    await slot.wipe();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_joinSlotKey, name);
    return slot;
  }

  /// The join attempt becomes the active stash, and the old one is deleted.
  Future<void> commitJoin() async {
    final join = await joining();
    if (join == null) return;
    final old = await active();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_activeSlotKey, join.name);
    await prefs.remove(_joinSlotKey);
    await old.wipe();
  }

  /// Deletes the join attempt. The active stash stays as it is.
  Future<void> cancelJoin() async {
    final join = await joining();
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_joinSlotKey);
    await join?.wipe();
  }

  /// Deletes both slots and device nicknames. The next stash goes in the
  /// first slot again.
  Future<void> reset() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_joinSlotKey);
    await prefs.remove(_activeSlotKey);
    for (final name in _slotNames) {
      await _slot(name).wipe();
    }
    for (final key in prefs.getKeys().toList()) {
      if (key.startsWith(_nicknamePrefix)) await prefs.remove(key);
    }
  }

  /// Deletes what a crash left behind: a slot that's neither active nor
  /// joining, e.g. the old stash of a join that committed just before.
  Future<void> recover() async {
    final prefs = await SharedPreferences.getInstance();
    final active = await _activeName();
    if (prefs.getString(_joinSlotKey) == active) {
      await prefs.remove(_joinSlotKey);
    }
    final join = prefs.getString(_joinSlotKey);
    for (final name in _slotNames) {
      if (name == active || name == join) continue;
      final slot = _slot(name);
      if (await slot.isOccupied()) await slot.wipe();
    }
  }

  // Local-only labels, not secret.
  static const _nicknamePrefix = 'stash.device_nickname.';

  Future<String?> deviceNickname(String deviceId) async {
    final prefs = await SharedPreferences.getInstance();
    return prefs.getString('$_nicknamePrefix$deviceId');
  }

  Future<void> saveDeviceNickname(String deviceId, String? nickname) async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_nicknamePrefix$deviceId';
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

/// One stash's identity, relay settings, local encryption key and files.
class StashSlot {
  StashSlot._(this._secrets, this._supportDir, this.name);

  final SecretStore _secrets;
  final Future<Directory> Function() _supportDir;

  /// Also the name of its directory.
  final String name;

  /// The first slot keeps the key names older installs use.
  String get _prefix =>
      name == IdentityStore._slotNames.first ? 'stash.' : 'stash.$name.';

  String get _seedKey => '${_prefix}identity.ed25519_seed';
  String get _secretKey => '${_prefix}identity.x25519_secret';
  String get _storageKeyKey => '${_prefix}storage_key';
  String get _relayUrlKey => '${_prefix}relay_url';
  String get _relayPassphraseKey => '${_prefix}relay_passphrase';

  /// Null when this slot holds no stash.
  Future<StoredIdentity?> read() async {
    final seedB64 = await _secrets.read(_seedKey);
    final secretB64 = await _secrets.read(_secretKey);
    if (seedB64 == null || secretB64 == null) return null;
    return StoredIdentity(base64Decode(seedB64), base64Decode(secretB64));
  }

  Future<void> save(StoredIdentity identity) async {
    await _secrets.write(_seedKey, base64Encode(identity.ed25519Seed));
    await _secrets.write(_secretKey, base64Encode(identity.x25519Secret));
  }

  /// Wipes secrets, relay config and stash files, but not app preferences.
  /// Secrets go first so a failed file delete still lands on onboarding.
  Future<void> wipe() async {
    for (final key in [
      _seedKey,
      _secretKey,
      _storageKeyKey,
      _relayUrlKey,
      _relayPassphraseKey,
    ]) {
      await _secrets.delete(key);
    }
    final dir = await _dir();
    // Windows can't delete open files, and a just-disposed handle closes its
    // databases a moment later.
    for (var attempt = 1; await dir.exists(); attempt++) {
      try {
        await dir.delete(recursive: true);
      } on FileSystemException {
        if (attempt == 5) rethrow;
        await Future<void>.delayed(Duration(milliseconds: 200 * attempt));
      }
    }
  }

  Future<bool> isOccupied() async =>
      await _secrets.read(_seedKey) != null || await (await _dir()).exists();

  static const _stashFiles = [
    'items.sqlite3',
    'membership.sqlite3',
    'epoch.sqlite3',
  ];

  Future<Directory> _dir() async {
    final support = await _supportDir();
    return Directory('${support.path}${Platform.pathSeparator}$name');
  }

  /// A dedicated subdirectory, because on Linux/Windows shared preferences
  /// live in the support dir itself and must survive a wipe. Older installs
  /// kept stash files directly in the support dir; they are moved here once.
  Future<String> dataDir() async {
    final dir = await _dir();
    if (!await dir.exists()) {
      await dir.create(recursive: true);
      if (name == IdentityStore._slotNames.first) {
        await _migrateLegacyLayout(await _supportDir(), dir);
      }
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

  /// Local-only key for encryption at rest. Throws instead of minting a new
  /// key when data already exists, since that data would become unreadable.
  Future<List<int>> storageKey() async {
    final existing = await _secrets.read(_storageKeyKey);
    if (existing != null) return base64Decode(existing);
    if (await _hasStashData()) {
      throw StateError(
        'The key that encrypts this device\'s local data is missing from the system keyring, '
        'so the existing local data can\'t be opened.',
      );
    }

    final rng = Random.secure();
    final key = Uint8List.fromList(List.generate(32, (_) => rng.nextInt(256)));
    await _secrets.write(_storageKeyKey, base64Encode(key));
    return key;
  }

  /// Null means no relay. No default.
  Future<String?> relayUrl() => _secrets.read(_relayUrlKey);

  Future<void> saveRelayUrl(String? url) {
    if (url == null || url.isEmpty) return _secrets.delete(_relayUrlKey);
    return _secrets.write(_relayUrlKey, url);
  }

  /// Null means a public relay. Kept local, never synced.
  Future<String?> relayPassphrase() => _secrets.read(_relayPassphraseKey);

  Future<void> saveRelayPassphrase(String? passphrase) {
    if (passphrase == null || passphrase.isEmpty) {
      return _secrets.delete(_relayPassphraseKey);
    }
    return _secrets.write(_relayPassphraseKey, passphrase);
  }
}
