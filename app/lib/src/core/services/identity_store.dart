// Where this device's private key material and on-disk data directory live
// between launches. Deliberately the *only* file that touches secure
// storage / the filesystem for this purpose — everything else asks
// [IdentityStore], never `flutter_secure_storage`/`path_provider` directly.
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// The two secrets `StashHandle.generateIdentity()` returns, persisted so
/// the same identity comes back on every launch instead of a fresh one.
class StoredIdentity {
  final Uint8List ed25519Seed;
  final Uint8List x25519Secret;

  const StoredIdentity(this.ed25519Seed, this.x25519Secret);
}

class IdentityStore {
  static const _seedKey = 'stash.identity.ed25519_seed';
  static const _secretKey = 'stash.identity.x25519_secret';

  final _secure = const FlutterSecureStorage();

  /// Reads the persisted identity, or `null` if this device has never
  /// generated/imported one (i.e. first launch — show onboarding).
  Future<StoredIdentity?> read() async {
    final seedB64 = await _secure.read(key: _seedKey);
    final secretB64 = await _secure.read(key: _secretKey);
    if (seedB64 == null || secretB64 == null) return null;
    return StoredIdentity(base64Decode(seedB64), base64Decode(secretB64));
  }

  Future<void> save(StoredIdentity identity) async {
    await _secure.write(key: _seedKey, value: base64Encode(identity.ed25519Seed));
    await _secure.write(key: _secretKey, value: base64Encode(identity.x25519Secret));
  }

  /// Wipes the stored identity. Does not touch `data_dir` on disk — that's
  /// a separate, deliberate decision (leaving a device's group entirely
  /// would need its own explicit flow, not a side effect of this).
  Future<void> clear() async {
    await _secure.delete(key: _seedKey);
    await _secure.delete(key: _secretKey);
  }

  /// Wipes everything this device has set up for its stash: identity,
  /// storage key, relay config, and the stash's own files under `dataDir()`
  /// (app preferences elsewhere in the app support directory are left
  /// alone). Used both for abandoning an unfinished "join a stash" attempt
  /// (nothing of value exists yet) and for the explicit "Reset local data"
  /// action, where a paired device gets its items back from the rest of its
  /// group after re-pairing. Delete failures (e.g. a file still locked on
  /// Windows) are rethrown only after every secret is already gone, so the
  /// next launch starts at onboarding either way.
  Future<void> wipeAll() async {
    await clear();
    await _secure.delete(key: _storageKeyKey);
    await _secure.delete(key: _relayUrlKey);
    await _secure.delete(key: _relayPassphraseKey);
    final dir = Directory(await dataDir());
    if (await dir.exists()) await dir.delete(recursive: true);
  }

  /// The stash's own files (`StashHandle`'s SQLite stores + `blobs/`).
  static const _stashFiles = ['items.sqlite3', 'membership.sqlite3', 'epoch.sqlite3'];

  /// The directory `StashHandle` persists its SQLite/blob store under —
  /// stable across launches, one per app install. A dedicated `stash/`
  /// subdirectory of the app support dir, so wiping it can't take app
  /// preferences (on Linux/Windows `shared_preferences.json` lives in the
  /// support dir itself) down with it. Installs from before this layout kept
  /// the files directly in the support dir; they're moved over once here.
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
    String join(Directory d, String name) => '${d.path}${Platform.pathSeparator}$name';
    for (final name in _stashFiles) {
      // SQLite sidecars (`-wal`/`-shm`/`-journal`) must travel with their
      // database or the moved copy could be missing committed data.
      for (final suffix in ['', '-wal', '-shm', '-journal']) {
        final file = File(join(support, '$name$suffix'));
        if (await file.exists()) await file.rename(join(target, '$name$suffix'));
      }
    }
    final blobs = Directory(join(support, 'blobs'));
    if (await blobs.exists()) await blobs.rename(join(target, 'blobs'));
  }

  /// Whether a stash database already exists on disk — i.e. whether a
  /// storage key *must* already exist for it (see `storageKey`).
  Future<bool> _hasStashData() async {
    final dir = await dataDir();
    return File('$dir${Platform.pathSeparator}${_stashFiles.first}').exists();
  }

  static const _storageKeyKey = 'stash.storage_key';

  /// The local-only AEAD key that encrypts the item log and epoch store at
  /// rest (`StashHandle.createNew`/`startUnpaired`/`open`'s `storageKey`
  /// parameter — see `stash_storage`'s crate doc and docs/roadmap.md's
  /// "desktop-only local encryption at rest"). Generated once per install
  /// and persisted the same way as the identity secrets above — this key
  /// has nothing to do with any device or group identity, it only ever
  /// protects this one device's local SQLite files.
  ///
  /// Only ever generated when there's no encrypted data yet: if a database
  /// exists but its key is gone (keyring reset, secure storage cleared),
  /// silently minting a new key would make that data permanently unreadable
  /// *and* hide why — throw instead, so the user sees the real cause and can
  /// choose "Reset local data".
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

  /// `null` means no relay has been configured yet — deliberately no
  /// hardcoded default (see docs/roadmap.md's "Relay choice" item):
  /// onboarding requires picking one explicitly, self-hosted or otherwise,
  /// rather than silently defaulting every install onto one operator.
  Future<String?> relayUrl() => _secure.read(key: _relayUrlKey);

  /// `null` (or empty) clears the relay entirely, going back to purely
  /// local use — a legitimate, permanent choice, not just an onboarding
  /// default (see docs/roadmap.md's "Relay choice" item).
  Future<void> saveRelayUrl(String? url) {
    if (url == null || url.isEmpty) {
      return _secure.delete(key: _relayUrlKey);
    }
    return _secure.write(key: _relayUrlKey, value: url);
  }

  /// The passphrase for a *private* relay (see `StashHandle.createNew`'s
  /// `relayPassphrase` param) — `null` means the relay is public, no auth
  /// sent. Stored alongside `relayUrl`, not synced through the group's CRDT
  /// log; see docs/roadmap.md for why (avoids the flat-trust redirection
  /// issue any synced relay config would inherit from membership/epoch
  /// rotation).
  Future<String?> relayPassphrase() => _secure.read(key: _relayPassphraseKey);

  /// `null` (or empty) clears the passphrase, making the relay public again.
  Future<void> saveRelayPassphrase(String? passphrase) {
    if (passphrase == null || passphrase.isEmpty) {
      return _secure.delete(key: _relayPassphraseKey);
    }
    return _secure.write(key: _relayPassphraseKey, value: passphrase);
  }

  // Device nicknames are purely local labels this device applies to other
  // members for its own display — never replicated, so plain (non-secure)
  // prefs are fine here, unlike the identity material above.
  static const _nicknamePrefix = 'stash.device_nickname.';

  Future<String?> deviceNickname(Uint8List deviceId) async {
    final prefs = await SharedPreferences.getInstance();
    return prefs.getString('$_nicknamePrefix${base64Encode(deviceId)}');
  }

  /// `null` (or empty) clears the nickname for `deviceId`.
  Future<void> saveDeviceNickname(Uint8List deviceId, String? nickname) async {
    final prefs = await SharedPreferences.getInstance();
    final key = '$_nicknamePrefix${base64Encode(deviceId)}';
    if (nickname == null || nickname.trim().isEmpty) {
      await prefs.remove(key);
    } else {
      await prefs.setString(key, nickname.trim());
    }
  }

  /// All saved nicknames, keyed by base64(device_id) — for one bulk load on
  /// startup instead of one prefs read per device.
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
