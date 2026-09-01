// Wraps the generated FRB bindings (`../../rust/api.dart`) and the identity
// bookkeeping (`identity_store.dart`) into the single reactive object every
// page listens to. Nothing in `features/` talks to `StashHandle` or
// `IdentityStore` directly — this is the one seam.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust/api.dart';
import '../utils/describe_error.dart';
import '../utils/looks_like_url.dart';
import 'identity_store.dart';

/// A snapshot of `StashEvent.transferProgress` for one item — see that
/// event's doc comment on the Rust side for what `totalBytes == 0` means.
class TransferProgressInfo {
  final TransferDirection direction;
  final int sentBytes;
  final int totalBytes;

  const TransferProgressInfo({required this.direction, required this.sentBytes, required this.totalBytes});

  /// `null` (not `0.0`) when `totalBytes` is unknown — callers should show
  /// an indeterminate indicator rather than a bar stuck at 0%.
  double? get fraction => totalBytes > 0 ? sentBytes / totalBytes : null;
}

enum StashLifecycle {
  /// Reading the stored identity — briefly, on launch.
  loading,

  /// No identity yet: show onboarding (create new / join existing).
  needsOnboarding,

  /// A stash is open and `handle` is usable.
  ready,
}

class StashService extends ChangeNotifier {
  final IdentityStore _identityStore = IdentityStore();

  static const _backgroundSyncKey = 'stash.background_sync_enabled';

  StashLifecycle lifecycle = StashLifecycle.loading;
  StashHandle? _handle;
  StashHandle get handle => _handle!;

  Uint8List? ownDeviceId;
  List<ItemView> items = [];
  List<DeviceView> members = [];
  SyncSummaryView? lastSyncSummary;
  SyncPathView? lastSyncPath;
  DateTime? lastSyncAt;
  bool backgroundSyncOn = false;
  bool syncing = false;
  String? lastError;

  /// Set when `bootstrap()` found a stored identity but failed to actually
  /// open the stash (e.g. a local store from before an incompatible format
  /// change — see docs/roadmap.md's "reset local data" item, which doesn't
  /// exist yet: there is currently no in-app recovery from this beyond
  /// clearing the app's data directory/secure storage by hand). `null` in
  /// every other case, including a completely fresh install. Surfaced by
  /// [OnboardingPage] so a failure here reads as an explained fallback
  /// rather than the app silently forgetting an existing stash.
  String? bootstrapError;

  StreamSubscription<StashEvent>? _eventSub;

  /// Decrypted attachment bytes, keyed by the item id's base64 — fetched
  /// once per item and reused for every card rebuild/scroll instead of
  /// re-pulling (and re-decrypting) the whole file from disk every time.
  /// Unbounded: fine for a personal stash's item count, not for a huge one.
  final Map<String, Uint8List> _attachmentCache = {};
  static String _cacheKey(Uint8List id) => base64Encode(id);

  /// Downscaled preview bytes for image/video items, keyed like
  /// `_attachmentCache`. Separate from it because a thumbnail is much
  /// smaller and cheap to keep around even for a lot of items, whereas
  /// `_attachmentCache` holds full-resolution/full-size plaintext.
  ///
  /// Backed by `_thumbnailCacheDir` on disk as well as this in-memory map —
  /// Android in particular kills the whole process just from backgrounding
  /// far more readily than desktop does, which wipes an in-memory-only
  /// cache and makes every thumbnail regenerate (full decrypt + downscale)
  /// on every reopen. See `_cachedThumbnail`/`_storeThumbnail`.
  final Map<String, Uint8List> _thumbnailCache = {};
  Directory? _thumbnailCacheDir;

  /// This device's local labels for other members — never replicated, see
  /// `IdentityStore.deviceNickname`'s doc.
  final Map<String, String> _deviceNicknames = {};

  /// Live upload/download progress per item, keyed the same way as
  /// `_attachmentCache`. Cleared once the transfer it describes finishes
  /// (successfully or not) — the item's own `synced` flag reflects the
  /// outcome from then on, see `StashEvent.transferProgress`'s doc comment.
  final Map<String, TransferProgressInfo> transferProgress = {};

  /// Reads the stored identity (if any) and opens the existing stash, or
  /// leaves `lifecycle == needsOnboarding` for the caller to show onboarding.
  /// A `null` `relayUrl` is a legitimate, permanent state (purely local
  /// use — see `createNewStash`'s doc comment), not a reason to redirect to
  /// onboarding on its own.
  Future<void> bootstrap() async {
    final identity = await _identityStore.read();
    if (identity == null) {
      lifecycle = StashLifecycle.needsOnboarding;
      notifyListeners();
      return;
    }
    try {
      final dataDir = await _identityStore.dataDir();
      final storageKey = await _identityStore.storageKey();
      final relayUrl = await _identityStore.relayUrl();
      final relayPassphrase = await _identityStore.relayPassphrase();
      final handle = await StashHandle.open(
        ed25519Seed: identity.ed25519Seed,
        x25519Secret: identity.x25519Secret,
        dataDir: dataDir,
        storageKey: storageKey,
        relayUrl: relayUrl,
        relayPassphrase: relayPassphrase,
      );
      await _attach(handle);
    } catch (e) {
      // A stored identity that fails to actually open (corrupt/incompatible
      // local store, wrong storage key, ...) must not crash the whole app
      // on launch — fall back to onboarding with the reason attached
      // (see `bootstrapError`'s doc) rather than an unhandled exception.
      debugPrint('StashService.bootstrap: failed to open existing stash: $e');
      bootstrapError = describeError(e);
      lifecycle = StashLifecycle.needsOnboarding;
      notifyListeners();
    }
  }

  /// `relayUrl`/`relayPassphrase` are whatever the onboarding relay-setup
  /// step collected — saved here so `bootstrap()` finds them on the next
  /// launch, same as the freshly generated identity right below. `relayUrl:
  /// null` means purely local use, or "decide later" — fine for a
  /// single-device stash; pairing a second device with no relay configured
  /// on either side means there's currently no way for them to sync (see
  /// docs/roadmap.md's "Relay choice" and "Direct sync" items).
  Future<void> createNewStash({String? relayUrl, String? relayPassphrase}) =>
      _bootstrapFresh(StashHandle.createNew, relayUrl: relayUrl, relayPassphrase: relayPassphrase);

  Future<void> startUnpairedStash({String? relayUrl, String? relayPassphrase}) =>
      _bootstrapFresh(StashHandle.startUnpaired, relayUrl: relayUrl, relayPassphrase: relayPassphrase);

  Future<void> _bootstrapFresh(
    Future<StashHandle> Function({
      required List<int> ed25519Seed,
      required List<int> x25519Secret,
      required String dataDir,
      required List<int> storageKey,
      String? relayUrl,
      String? relayPassphrase,
    })
    constructor, {
    String? relayUrl,
    String? relayPassphrase,
  }) async {
    final generated = await StashHandle.generateIdentity();
    await _identityStore.save(StoredIdentity(generated.ed25519Seed, generated.x25519Secret));
    await _identityStore.saveRelayUrl(relayUrl);
    await _identityStore.saveRelayPassphrase(relayPassphrase);
    final dataDir = await _identityStore.dataDir();
    final storageKey = await _identityStore.storageKey();
    final handle = await constructor(
      ed25519Seed: generated.ed25519Seed,
      x25519Secret: generated.x25519Secret,
      dataDir: dataDir,
      storageKey: storageKey,
      relayUrl: relayUrl,
      relayPassphrase: relayPassphrase,
    );
    await _attach(handle);
  }

  /// Abandons an in-progress "join a stash" attempt (see `PairingPage`'s
  /// `joiningFresh` handling) — undoes the local single-device setup
  /// `startUnpairedStash()` just created, so backing out of pairing before
  /// it actually succeeds doesn't leave a lone, ungrouped stash behind that
  /// a future launch would silently reopen as if it were a deliberate
  /// choice. Only meaningful before pairing succeeds; once
  /// `pairingApplyResponse` has run, this device has a real group and
  /// there's nothing left to "abandon".
  Future<void> cancelJoinAttempt() async {
    await _eventSub?.cancel();
    _eventSub = null;
    _handle = null;
    ownDeviceId = null;
    items = [];
    members = [];
    lastSyncSummary = null;
    lastSyncPath = null;
    lastSyncAt = null;
    backgroundSyncOn = false;
    syncing = false;
    lastError = null;
    bootstrapError = null;
    _attachmentCache.clear();
    _thumbnailCache.clear();
    _deviceNicknames.clear();
    transferProgress.clear();
    await _identityStore.wipeUnpairedAttempt();
    lifecycle = StashLifecycle.needsOnboarding;
    notifyListeners();
  }

  Future<void> _attach(StashHandle handle) async {
    _handle = handle;
    ownDeviceId = await handle.ownDeviceId();
    _deviceNicknames
      ..clear()
      ..addAll(await _identityStore.allDeviceNicknames());
    _thumbnailCacheDir = await _initThumbnailCacheDir();
    await Future.wait([_refreshItems(), _refreshMembers()]);
    _eventSub = handle.subscribeEvents().listen(_onEvent);
    // Restore the background-sync preference — merely remembering the
    // toggle's last position without this would be actively misleading
    // (it'd show "on" while nothing is actually polling until the user
    // flips it off and back on again).
    final prefs = await SharedPreferences.getInstance();
    if (prefs.getBool(_backgroundSyncKey) ?? false) {
      try {
        await handle.syncStart(directListenAddr: null);
        backgroundSyncOn = true;
      } on ApiError catch (e) {
        lastError = e.message;
      }
    }
    lifecycle = StashLifecycle.ready;
    notifyListeners();
  }

  void _onEvent(StashEvent event) {
    switch (event) {
      case StashEvent_ItemUpsert(:final field0):
        final idx = items.indexWhere((i) => _bytesEqual(i.id, field0.id));
        if (idx >= 0) {
          items[idx] = field0;
        } else {
          items.insert(0, field0);
        }
        // The transfer this progress described just finished (either way —
        // `field0.synced` says which) and always fires an `ItemUpsert`
        // right after, so this is the reliable point to clear it.
        transferProgress.remove(_cacheKey(field0.id));
      case StashEvent_ItemRemoved(:final id):
        items.removeWhere((i) => _bytesEqual(i.id, id));
        _attachmentCache.remove(_cacheKey(id));
        _thumbnailCache.remove(_cacheKey(id));
        transferProgress.remove(_cacheKey(id));
        unawaited(_deleteThumbnailFile(_cacheKey(id)));
      case StashEvent_TransferProgress(:final itemId, :final direction, :final sentBytes, :final totalBytes):
        transferProgress[_cacheKey(itemId)] = TransferProgressInfo(
          direction: direction,
          sentBytes: sentBytes.toInt(),
          totalBytes: totalBytes.toInt(),
        );
      case StashEvent_MemberJoined(:final field0):
        if (!members.any((m) => _bytesEqual(m.deviceId, field0.deviceId))) {
          members.add(field0);
        }
      case StashEvent_MemberLeft(:final deviceId):
        members.removeWhere((m) => _bytesEqual(m.deviceId, deviceId));
      case StashEvent_EpochChanged():
        // Nothing to show for this on its own — it always rides alongside a
        // MemberLeft the UI already reacted to (see `member_remove`).
        break;
      case StashEvent_SyncCompleted(:final path, :final summary):
        lastSyncPath = path;
        lastSyncSummary = summary;
        lastSyncAt = DateTime.now();
        // `SyncCompleted` fires for background/auto sync too (not just the
        // manual `syncNow()` below, which already refreshes itself) — items
        // pulled in from a peer never get their own `ItemUpsert` event (see
        // `bridge/src/api.rs`'s module doc), so without this, anything that
        // arrived while the app was merely open in the background would
        // never show up until the next manual sync or app restart.
        unawaited(Future.wait([_refreshItems(), _refreshMembers()]).then((_) => notifyListeners()));
    }
    notifyListeners();
  }

  Future<void> _refreshItems() async {
    items = await handle.itemsList();
  }

  Future<void> _refreshMembers() async {
    members = await handle.membersList();
  }

  Future<T> _guarded<T>(Future<T> Function() action) async {
    try {
      lastError = null;
      return await action();
    } on ApiError catch (e) {
      lastError = e.message;
      notifyListeners();
      rethrow;
    }
  }

  /// Stores `text` as a note — unless it's "obviously a link" (see
  /// `looksLikeUrl`), in which case it's stored the same way `addLinkItem`
  /// would, so e.g. a URL shared as plain text (some apps don't tag it as a
  /// proper URL share) or typed into the compose sheet's Note field still
  /// renders/behaves as a link. Only trims when reclassifying as a link —
  /// a genuine note's whitespace is left exactly as typed.
  Future<void> addTextItem(String text) => _guarded(() async {
    final trimmed = text.trim();
    if (looksLikeUrl(trimmed)) {
      await handle.itemAdd(contentType: 'text/uri-list', payload: Uint8List.fromList(utf8.encode(trimmed)));
      return;
    }
    await handle.itemAdd(contentType: 'text/plain', payload: Uint8List.fromList(utf8.encode(text)));
  });

  Future<void> addLinkItem(String url) => _guarded(() async {
    await handle.itemAdd(contentType: 'text/uri-list', payload: Uint8List.fromList(utf8.encode(url)));
  });

  Future<void> addFileItem({required String mimeType, required String fileName, required Uint8List bytes}) =>
      _guarded(() async {
        await handle.itemAddAttachment(contentType: fileName, mimeType: mimeType, plaintext: bytes);
      });

  Future<void> removeItem(Uint8List id) => _guarded(() => handle.itemRemove(id: id));

  /// Decrypted attachment bytes for `id`, cached after the first fetch (see
  /// `_attachmentCache`'s doc).
  Future<Uint8List?> attachmentBytes(Uint8List id) => _guarded(() async {
    final key = _cacheKey(id);
    final cached = _attachmentCache[key];
    if (cached != null) return cached;
    try {
      final bytes = await handle.itemGetAttachment(id: id);
      if (bytes != null) _attachmentCache[key] = bytes;
      return bytes;
    } finally {
      // Unlike an upload (which always ends in an `ItemUpsert` that clears
      // this — see `_onEvent`), a download never touches the item itself,
      // so nothing else ever tells the UI "this transfer is over". Without
      // this, a finished download's progress entry lingers at 100% forever.
      if (transferProgress.remove(key) != null) notifyListeners();
    }
  });

  /// A small, downscaled preview of an image attachment for grid display —
  /// decoded at `maxDimension` instead of full resolution so a card never
  /// holds a full-size decoded bitmap, and cached (memory + disk, see
  /// `_thumbnailCache`'s doc) so re-scrolling the grid — or reopening the
  /// app — doesn't redo the fetch+decrypt+resize work. Still has to
  /// fetch+decrypt the full ciphertext on a genuine cache miss (there's no
  /// smaller payload at the protocol level yet — see the thumbnails plan's
  /// Phase 2) but only ever decodes/keeps the small version afterwards.
  Future<Uint8List?> thumbnailBytes(Uint8List id, {int maxDimension = 400}) => _guarded(() async {
    final key = _cacheKey(id);
    final cached = await _cachedThumbnail(key);
    if (cached != null) return cached;
    final full = await attachmentBytes(id);
    if (full == null) return null;
    final thumb = await _downscale(full, maxDimension);
    await _storeThumbnail(key, thumb);
    return thumb;
  });

  /// Checks the thumbnail cache for `id` without generating one on a miss —
  /// for a caller (video thumbnail extraction) that has its own, different
  /// way to produce the bytes on a miss.
  Future<Uint8List?> cachedThumbnail(Uint8List id) => _cachedThumbnail(_cacheKey(id));

  /// Caches an already-produced thumbnail (e.g. a video frame pulled by a
  /// native plugin) under `id`.
  Future<void> cacheThumbnail(Uint8List id, Uint8List bytes) => _storeThumbnail(_cacheKey(id), bytes);

  Future<Uint8List?> _cachedThumbnail(String key) async {
    final mem = _thumbnailCache[key];
    if (mem != null) return mem;
    final file = _thumbnailDiskFile(key);
    if (file == null || !await file.exists()) return null;
    final bytes = await file.readAsBytes();
    _thumbnailCache[key] = bytes;
    return bytes;
  }

  Future<void> _storeThumbnail(String key, Uint8List bytes) async {
    _thumbnailCache[key] = bytes;
    final file = _thumbnailDiskFile(key);
    if (file == null) return;
    try {
      await file.writeAsBytes(bytes, flush: true);
    } catch (_) {
      // Best-effort: a full disk or sandbox hiccup just means this
      // thumbnail regenerates next launch instead of loading from disk.
    }
  }

  Future<void> _deleteThumbnailFile(String key) async {
    final file = _thumbnailDiskFile(key);
    if (file == null) return;
    try {
      if (await file.exists()) await file.delete();
    } catch (_) {
      // Same best-effort reasoning as `_storeThumbnail` — an orphaned file
      // for a removed item is harmless clutter, not a correctness issue.
    }
  }

  File? _thumbnailDiskFile(String key) {
    final dir = _thumbnailCacheDir;
    if (dir == null) return null;
    return File('${dir.path}/${key.replaceAll('/', '_')}.bin');
  }

  Future<Directory> _initThumbnailCacheDir() async {
    final base = await getApplicationCacheDirectory();
    final dir = Directory('${base.path}/thumbnails');
    if (!await dir.exists()) await dir.create(recursive: true);
    return dir;
  }

  static Future<Uint8List> _downscale(Uint8List bytes, int maxDimension) async {
    // Only `targetWidth` is set (not `targetHeight`) so the decoder preserves
    // the original aspect ratio — the grid crops to a square via
    // `BoxFit.cover` afterwards, so this just avoids pre-distorting the image.
    final codec = await ui.instantiateImageCodec(bytes, targetWidth: maxDimension, allowUpscaling: false);
    final frame = await codec.getNextFrame();
    final data = await frame.image.toByteData(format: ui.ImageByteFormat.png);
    frame.image.dispose();
    return data!.buffer.asUint8List();
  }

  /// Writes `item`'s decrypted attachment to a cache file under the item's
  /// original file name (`item.contentType` — see that field's doc comment
  /// on `ItemView`) so platform APIs that need a real file path — sharing
  /// it via the OS share sheet, or `video_player`, which has no
  /// straight-from-memory constructor — have something to point at.
  /// Reused across calls as long as the file's still there with the right
  /// size; the OS is free to clear its temp dir between launches.
  Future<String?> attachmentTempFilePath(ItemView item) => _guarded(() async {
    final bytes = await attachmentBytes(item.id);
    if (bytes == null) return null;
    final dir = await getTemporaryDirectory();
    final name = item.contentType.isNotEmpty ? item.contentType : 'attachment';
    final file = File('${dir.path}/stash_attachment_${_cacheKey(item.id).replaceAll('/', '_')}_$name');
    if (!await file.exists() || await file.length() != bytes.length) {
      await file.writeAsBytes(bytes, flush: true);
    }
    return file.path;
  });

  Future<Uint8List> pairingRequestBytes() => _guarded(() => handle.pairingRequestBytes());

  /// Existing-device side of pairing — accepts a scanned/pasted request and
  /// returns the response bytes to hand back to the new device.
  Future<Uint8List> pairingAccept(Uint8List requestBytes) => _guarded(() async {
    final response = await handle.pairingAccept(requestBytes: requestBytes);
    await _refreshMembers();
    return response;
  });

  /// New-device side of pairing — adopts the response's membership + epoch.
  Future<void> pairingApplyResponse(Uint8List responseBytes) => _guarded(() async {
    await handle.pairingApplyResponse(responseBytes: responseBytes);
    await Future.wait([_refreshItems(), _refreshMembers()]);
    notifyListeners();
  });

  /// Checks whether `pairingAccept` on some other device has already
  /// delivered a response for us via the relay (see `pairing_accept`'s doc
  /// on the Rust side). `null` just means nothing's arrived yet — not an
  /// error — so callers poll this on a timer rather than treat it as
  /// failure; the manual QR/paste flow (`pairingApplyResponse` above) always
  /// still works regardless.
  Future<Uint8List?> pairingPollResponse() => _guarded(() => handle.pairingPollResponse());

  Future<void> removeMember(Uint8List deviceId) => _guarded(() => handle.memberRemove(deviceId: deviceId));

  /// This device's local label for `deviceId`, or `null` if unset — see
  /// `IdentityStore.deviceNickname`'s doc on why this never leaves the device.
  String? nicknameFor(Uint8List deviceId) => _deviceNicknames[_cacheKey(deviceId)];

  /// Sets (or, with `null`/blank, clears) the local nickname for `deviceId`.
  Future<void> setNickname(Uint8List deviceId, String? nickname) async {
    await _identityStore.saveDeviceNickname(deviceId, nickname);
    final key = _cacheKey(deviceId);
    if (nickname == null || nickname.trim().isEmpty) {
      _deviceNicknames.remove(key);
    } else {
      _deviceNicknames[key] = nickname.trim();
    }
    notifyListeners();
  }

  /// Re-broadcasts every active item, for a device that just joined the
  /// group after some items already existed (see `resync_all`'s doc on the
  /// Rust side) — also retries any attachment blob upload that failed the
  /// first time. Returns how many items were processed.
  Future<int> resyncAll() => _guarded(() async => (await handle.resyncAll()).toInt());

  /// Retries one item stuck showing `synced: false` — the single-item
  /// counterpart to `resyncAll`, for a "Retry" action on a specific card
  /// instead of re-sending everything.
  Future<void> retrySyncItem(Uint8List id) => _guarded(() => handle.itemRetrySync(id: id));

  Future<SyncSummaryView> syncNow() => _guarded(() async {
    syncing = true;
    notifyListeners();
    try {
      final summary = await handle.syncNow();
      lastSyncSummary = summary;
      lastSyncAt = DateTime.now();
      await Future.wait([_refreshItems(), _refreshMembers()]);
      return summary;
    } finally {
      syncing = false;
      notifyListeners();
    }
  });

  Future<void> setBackgroundSync(bool on) => _guarded(() async {
    if (on) {
      await handle.syncStart(directListenAddr: null);
    } else {
      await handle.syncStop();
    }
    backgroundSyncOn = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_backgroundSyncKey, on);
  });

  Future<String?> relayUrl() => _identityStore.relayUrl();

  /// Persists a new relay URL, or `null`/empty to go back to purely local
  /// use. Takes effect the next time the stash is opened (the running
  /// `StashHandle` already has its `MailboxClient` fixed) — deliberately
  /// not a live-reconnect, to keep this simple.
  Future<void> setRelayUrl(String? url) => _identityStore.saveRelayUrl(url);

  /// `null` means the relay is public (no auth sent). See `setRelayUrl`'s
  /// doc — takes effect next launch, same non-live-reconnect trade-off.
  Future<String?> relayPassphrase() => _identityStore.relayPassphrase();

  Future<void> setRelayPassphrase(String? passphrase) => _identityStore.saveRelayPassphrase(passphrase);

  @override
  void dispose() {
    _eventSub?.cancel();
    super.dispose();
  }
}

bool _bytesEqual(Uint8List a, Uint8List b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i] != b[i]) return false;
  }
  return true;
}
