// Where this device's private key material and on-disk data directory live
// between launches. Deliberately the *only* file that touches secure
// storage / the filesystem for this purpose — everything else asks
// [IdentityStore], never `flutter_secure_storage`/`path_provider` directly.
import 'dart:convert';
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
    return StoredIdentity(
      base64Decode(seedB64),
      base64Decode(secretB64),
    );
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

  /// The directory `StashHandle` persists its SQLite/blob store under —
  /// stable across launches, one per app install.
  Future<String> dataDir() async {
    final dir = await getApplicationSupportDirectory();
    return dir.path;
  }

  static const _storageKeyKey = 'stash.storage_key';

  /// The local-only AEAD key that encrypts the item log and epoch store at
  /// rest (`StashHandle.createNew`/`startUnpaired`/`open`'s `storageKey`
  /// parameter — see `stash_storage`'s crate doc and ROADMAP.md's
  /// "desktop-only local encryption at rest"). Generated once per install
  /// and persisted the same way as the identity secrets above — this key
  /// has nothing to do with any device or group identity, it only ever
  /// protects this one device's local SQLite files.
  Future<List<int>> storageKey() async {
    final existing = await _secure.read(key: _storageKeyKey);
    if (existing != null) return base64Decode(existing);

    final rng = Random.secure();
    final key = Uint8List.fromList(List.generate(32, (_) => rng.nextInt(256)));
    await _secure.write(key: _storageKeyKey, value: base64Encode(key));
    return key;
  }

  static const _relayUrlKey = 'stash.relay_url';
  static const defaultRelayUrl = 'https://stash-relay.skumantz.dev'; //TODO: remove this

  Future<String> relayUrl() async => await _secure.read(key: _relayUrlKey) ?? defaultRelayUrl;

  Future<void> saveRelayUrl(String url) => _secure.write(key: _relayUrlKey, value: url);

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
