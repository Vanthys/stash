// Where this device's private key material and on-disk data directory live
// between launches. Deliberately the *only* file that touches secure
// storage / the filesystem for this purpose — everything else asks
// [IdentityStore], never `flutter_secure_storage`/`path_provider` directly.
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:path_provider/path_provider.dart';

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

  static const _relayUrlKey = 'stash.relay_url';
  static const defaultRelayUrl = 'https://stash-relay.skumantz.dev'; //TODO: remove this

  Future<String> relayUrl() async => await _secure.read(key: _relayUrlKey) ?? defaultRelayUrl;

  Future<void> saveRelayUrl(String url) => _secure.write(key: _relayUrlKey, value: url);
}
