import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart' show AppLifecycleState, WidgetsBinding, WidgetsBindingObserver;
import 'package:flutter/services.dart' show PlatformException;
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust/api.dart';
import '../utils/describe_error.dart';
import 'app_log.dart';
import '../utils/looks_like_url.dart';
import 'identity_store.dart';

extension ItemQueryCopy on ItemQuery {
  ItemQuery copyWith({
    String? text,
    List<ItemKind>? kinds,
    bool? unsyncedOnly,
    SortOrder? sort,
    GroupBy? groupBy,
  }) =>
      ItemQuery(
        text: text ?? this.text,
        kinds: kinds ?? this.kinds,
        createdAfterMs: createdAfterMs,
        createdBeforeMs: createdBeforeMs,
        unsyncedOnly: unsyncedOnly ?? this.unsyncedOnly,
        sort: sort ?? this.sort,
        groupBy: groupBy ?? this.groupBy,
      );

  /// Drops every filter but keeps the view (sort and grouping).
  ItemQuery cleared() => StashService.defaultQuery.copyWith(sort: sort, groupBy: groupBy);
}

class TransferProgressInfo {
  final TransferDirection direction;
  final int sentBytes;
  final int totalBytes;

  const TransferProgressInfo({required this.direction, required this.sentBytes, required this.totalBytes});

  /// Null when `totalBytes` is unknown.
  double? get fraction => totalBytes > 0 ? sentBytes / totalBytes : null;
}

enum StashLifecycle {
  loading,

  needsOnboarding,

  /// Unpaired stash created to join a group. Persisted so a killed app
  /// resumes the join instead of leaving a lone stash.
  joining,

  ready,
}

class StashService extends ChangeNotifier with WidgetsBindingObserver {
  final IdentityStore _identityStore = IdentityStore();

  static const _backgroundSyncKey = 'stash.background_sync_enabled';
  static const _viewSortKey = 'stash.view_sort';
  static const _viewGroupKey = 'stash.view_group';
  static const _joinPendingKey = 'stash.join_pending';
  static const _pendingMembersKey = 'stash.pending_members';

  StashLifecycle lifecycle = StashLifecycle.loading;
  StashHandle? _handle;
  StashHandle get handle => _handle!;

  Future<String> dataDirPath() => _identityStore.dataDir();

  /// False while detached. Timers that can outlive their screen must check this before using [handle].
  bool get hasHandle => _handle != null;

  Uint8List? ownDeviceId;
  List<ItemView> items = [];

  /// Null if the item is no longer in the list.
  ItemView? itemById(Uint8List id) {
    for (final item in items) {
      if (_bytesEqual(item.id, id)) return item;
    }
    return null;
  }

  static const defaultQuery = ItemQuery(
    text: '',
    kinds: [],
    unsyncedOnly: false,
    sort: SortOrder.createdDesc,
    groupBy: GroupBy.none,
  );

  /// Filtered in Rust. [items] stays unfiltered.
  ItemQuery query = defaultQuery;
  List<ItemGroup> results = [];

  bool get isFiltering => query.text.trim().isNotEmpty || query.kinds.isNotEmpty || query.unsyncedOnly;

  Timer? _queryDebounce;
  int _queryGeneration = 0;

  void setQuery(ItemQuery next, {bool debounce = false}) {
    query = next;
    notifyListeners();
    _queryDebounce?.cancel();
    if (debounce) {
      _queryDebounce = Timer(const Duration(milliseconds: 150), _rerunQuery);
    } else {
      _rerunQuery();
    }
  }

  /// Sort and grouping persist, unlike filters.
  Future<void> setView({SortOrder? sort, GroupBy? groupBy}) async {
    setQuery(query.copyWith(sort: sort, groupBy: groupBy));
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_viewSortKey, query.sort.name);
    await prefs.setString(_viewGroupKey, query.groupBy.name);
  }

  Future<void> _loadView() async {
    final prefs = await SharedPreferences.getInstance();
    query = defaultQuery.copyWith(
      sort: SortOrder.values.asNameMap()[prefs.getString(_viewSortKey)],
      groupBy: GroupBy.values.asNameMap()[prefs.getString(_viewGroupKey)],
    );
  }

  void _rerunQuery() => unawaited(_runQuery().then((_) => notifyListeners()));

  /// Coalesces item event bursts into at most one query per window.
  void _scheduleQuery() {
    if (_queryDebounce?.isActive ?? false) return;
    _queryDebounce = Timer(const Duration(milliseconds: 250), _rerunQuery);
  }

  Future<void> _runQuery() async {
    if (!hasHandle) return;
    final generation = ++_queryGeneration;
    final groups = await handle.itemsQuery(
      query: query,
      utcOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
    );
    // Superseded by a newer query.
    if (generation != _queryGeneration) return;
    results = groups;
  }

  List<DeviceView> members = [];
  SyncSummaryView? lastSyncSummary;
  SyncPathView? lastSyncPath;
  DateTime? lastSyncAt;
  bool backgroundSyncOn = false;
  bool syncing = false;
  String? lastError;

  bool hasRelay = false;

  /// Kept apart from [lastError] so a successful poll can clear just this.
  String? syncError;

  /// Why a stored identity failed to open. Shown on onboarding next to reset.
  String? bootstrapError;

  StreamSubscription<StashEvent>? _eventSub;

  /// Decrypted attachment bytes by item id. Unbounded.
  final Map<String, Uint8List> _attachmentCache = {};

  static const _tempFilePrefix = 'stash_attachment_';

  /// Decrypted temp files by path, with how many callers hold each.
  final Map<String, int> _tempFileHolders = {};

  /// One-shot toast for outcomes that land while the causing screen is replaced.
  String? pendingNotice;

  String? takeNotice() {
    final notice = pendingNotice;
    pendingNotice = null;
    return notice;
  }

  static String _cacheKey(Uint8List id) => base64Encode(id);

  /// Also persisted to disk, since Android readily kills backgrounded apps.
  final Map<String, Uint8List> _thumbnailCache = {};
  Directory? _thumbnailCacheDir;

  /// Local only, never replicated.
  final Map<String, String> _deviceNicknames = {};

  /// Per item, so a progress tick rebuilds only what shows that item, not
  /// every listener of the service. Cleared when the transfer finishes;
  /// `synced` reports the outcome.
  final Map<String, ValueNotifier<TransferProgressInfo?>> _transferProgress = {};

  /// Null while no transfer is running.
  ValueListenable<TransferProgressInfo?> transferProgress(Uint8List id) => _progressNotifier(_cacheKey(id));

  ValueNotifier<TransferProgressInfo?> _progressNotifier(String key) =>
      _transferProgress.putIfAbsent(key, () => ValueNotifier(null));

  void _clearProgress(String key) => _transferProgress[key]?.value = null;

  Future<void> bootstrap() async {
    WidgetsBinding.instance.addObserver(this);
    unawaited(_purgeTempFiles());
    try {
      final identity = await _identityStore.read();
      if (identity == null) {
        lifecycle = StashLifecycle.needsOnboarding;
        notifyListeners();
        return;
      }
      final handle = await _openExisting(identity);
      final prefs = await SharedPreferences.getInstance();
      await _attach(handle, joining: prefs.getBool(_joinPendingKey) ?? false);
    } catch (e) {
      debugPrint('StashService.bootstrap: failed to open existing stash: $e');
      bootstrapError = e is PlatformException
          ? "Couldn't access the system keyring (${e.message ?? e.code}). Stash keeps its keys in the "
                'Secret Service: on KDE enable KWallet\'s Secret Service integration, or install and unlock '
                'gnome-keyring, then restart the app.'
          : describeError(e);
      lifecycle = StashLifecycle.needsOnboarding;
      notifyListeners();
    }
  }

  Future<StashHandle> _openExisting(StoredIdentity identity) async {
    return StashHandle.open(
      ed25519Seed: identity.ed25519Seed,
      x25519Secret: identity.x25519Secret,
      dataDir: await _identityStore.dataDir(),
      storageKey: await _identityStore.storageKey(),
      relayUrl: await _identityStore.relayUrl(),
      relayPassphrase: await _identityStore.relayPassphrase(),
    );
  }

  /// Needed for relay changes: the relay client is fixed at construction.
  Future<void> reopen() async {
    final identity = await _identityStore.read();
    if (identity == null || _handle == null) return;
    final wasJoining = lifecycle == StashLifecycle.joining;
    await _detach();
    await _attach(await _openExisting(identity), joining: wasJoining);
  }

  /// A null `relayUrl` means local-only use.
  Future<void> createNewStash({String? relayUrl, String? relayPassphrase}) =>
      _bootstrapFresh(StashHandle.createNew, relayUrl: relayUrl, relayPassphrase: relayPassphrase);

  Future<void> startUnpairedStash({String? relayUrl, String? relayPassphrase}) =>
      _bootstrapFresh(StashHandle.startUnpaired, relayUrl: relayUrl, relayPassphrase: relayPassphrase, joining: true);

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
    bool joining = false,
  }) async {
    // Stale files from an earlier attempt would leak in, e.g. an old identity
    // as a ghost member.
    await _identityStore.wipeAll();
    final generated = await StashHandle.generateIdentity();
    final handle = await constructor(
      ed25519Seed: generated.ed25519Seed,
      x25519Secret: generated.x25519Secret,
      dataDir: await _identityStore.dataDir(),
      storageKey: await _identityStore.storageKey(),
      relayUrl: relayUrl,
      relayPassphrase: relayPassphrase,
    );
    // Saved only after creation so a failed create leaves nothing to reopen.
    await _identityStore.save(StoredIdentity(generated.ed25519Seed, generated.x25519Secret));
    await _identityStore.saveRelayUrl(relayUrl);
    await _identityStore.saveRelayPassphrase(relayPassphrase);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_joinPendingKey, joining);
    bootstrapError = null;
    await _attach(handle, joining: joining);
  }

  Future<void> cancelJoinAttempt() => resetLocalData();

  /// Paired devices get their items back from the group after re-pairing.
  Future<void> resetLocalData() async {
    String? failure;
    // Nothing may stop the reset from reaching onboarding. Steps are
    // time-bounded because keyring or FFI calls can hang.
    Future<void> step(String name, Future<void> Function() body) async {
      try {
        await body().timeout(const Duration(seconds: 10));
      } catch (e) {
        debugPrint('resetLocalData: $name failed: $e');
        failure ??= describeError(e);
      }
    }

    AppLog.instance.info('leaving stash: resetting local data');
    await step('detach', _detach);
    await step('clear prefs', () async {
      final prefs = await SharedPreferences.getInstance();
      await prefs.remove(_joinPendingKey);
      await prefs.remove(_backgroundSyncKey);
      await prefs.remove(_pendingMembersKey);
      _pendingMembers = null;
    });
    // `wipeAll` deletes secrets first, so the next launch starts clean anyway.
    await step('wipe', _identityStore.wipeAll);
    await step('temp files', _purgeTempFiles);
    bootstrapError = failure == null ? null : 'Some local files could not be deleted: $failure';
    lifecycle = StashLifecycle.needsOnboarding;
    notifyListeners();
  }

  /// Background sync must be stopped explicitly, or the Rust loop keeps
  /// polling until finalization.
  Future<void> _detach() async {
    final handle = _handle;
    _handle = null;
    _pendingTimer?.cancel();
    _pendingTimer = null;
    _pendingMembers = null;
    // Not awaited: cancelling this subscription can hang.
    final sub = _eventSub;
    _eventSub = null;
    if (sub != null) {
      unawaited(sub.cancel().then((_) {}, onError: (Object e) => debugPrint('_detach: event cancel failed: $e')));
    }
    if (handle != null) {
      try {
        await handle.syncStop().timeout(const Duration(seconds: 2));
      } catch (e) {
        debugPrint('_detach: syncStop failed: $e');
      }
      handle.dispose();
    }
    ownDeviceId = null;
    items = [];
    _queryDebounce?.cancel();
    _queryGeneration++;
    query = defaultQuery;
    results = [];
    members = [];
    lastSyncSummary = null;
    lastSyncPath = null;
    lastSyncAt = null;
    backgroundSyncOn = false;
    _syncPausedInBackground = false;
    syncing = false;
    lastError = null;
    syncError = null;
    _attachmentCache.clear();
    _thumbnailCache.clear();
    _deviceNicknames.clear();
    for (final progress in _transferProgress.values) {
      progress.value = null;
    }
  }

  Future<void> _attach(StashHandle handle, {bool joining = false}) async {
    _handle = handle;
    hasRelay = await _identityStore.relayUrl() != null;
    ownDeviceId = await handle.ownDeviceId();
    _deviceNicknames
      ..clear()
      ..addAll(await _identityStore.allDeviceNicknames());
    _thumbnailCacheDir = await _initThumbnailCacheDir();
    await _loadView();
    await Future.wait([_refreshItems(), _refreshMembers()]);
    _watchPending();
    _eventSub = handle.subscribeEvents().listen(_onEvent);
    final prefs = await SharedPreferences.getInstance();
    if (prefs.getBool(_backgroundSyncKey) ?? false) {
      try {
        await handle.syncStart(directListenAddr: null);
        backgroundSyncOn = true;
      } on ApiError catch (e) {
        lastError = e.message;
      }
    }
    lifecycle = joining ? StashLifecycle.joining : StashLifecycle.ready;
    notifyListeners();
  }

  /// Turns on background sync, otherwise a freshly joined device receives nothing.
  Future<void> _completeJoin() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_joinPendingKey);
    pendingNotice = 'Joined the stash. Existing items will arrive shortly.';
    lifecycle = StashLifecycle.ready;
    notifyListeners();
    if (hasRelay) {
      try {
        await setBackgroundSync(true);
      } catch (_) {}
      unawaited(syncNow().then((_) {}, onError: (_) {}));
    }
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
        // A finished upload always ends in an ItemUpsert.
        _clearProgress(_cacheKey(field0.id));
        _scheduleQuery();
      case StashEvent_ItemRemoved(:final id):
        items.removeWhere((i) => _bytesEqual(i.id, id));
        _attachmentCache.remove(_cacheKey(id));
        _thumbnailCache.remove(_cacheKey(id));
        _clearProgress(_cacheKey(id));
        unawaited(_deleteThumbnailFile(_cacheKey(id)));
        _scheduleQuery();
      case StashEvent_TransferProgress(:final itemId, :final direction, :final sentBytes, :final totalBytes):
        _progressNotifier(_cacheKey(itemId)).value = TransferProgressInfo(
          direction: direction,
          sentBytes: sentBytes.toInt(),
          totalBytes: totalBytes.toInt(),
        );
        return;
      case StashEvent_MemberJoined(:final field0):
        AppLog.instance.info('member joined: ${_cacheKey(Uint8List.fromList(field0.deviceId)).substring(0, 8)}');
        if (!members.any((m) => _bytesEqual(m.deviceId, field0.deviceId))) {
          members.add(field0);
        }
      case StashEvent_MemberLeft(:final deviceId):
        AppLog.instance.info('member left: ${_cacheKey(Uint8List.fromList(deviceId)).substring(0, 8)}');
        members.removeWhere((m) => _bytesEqual(m.deviceId, deviceId));
      case StashEvent_EpochChanged():
        // Always accompanies a MemberLeft.
        break;
      case StashEvent_SyncError(:final message):
        // From a poll that was still running when the app was paused.
        if (_syncPausedInBackground) return;
        // Repeats on every poll. Only rebuild on change.
        if (message == syncError) return;
        syncError = message;
        AppLog.instance.warning('sync error: $message');
      case StashEvent_SyncCompleted(:final path, :final summary):
        syncError = null;
        lastSyncPath = path;
        lastSyncSummary = summary;
        lastSyncAt = DateTime.now();
        // Items pulled from peers get no ItemUpsert of their own.
        if (summary.applied > BigInt.zero) {
          unawaited(Future.wait([_refreshItems(), _refreshMembers()]).then((_) => notifyListeners()));
        }
    }
    notifyListeners();
  }

  Future<void> _refreshItems() async {
    items = await handle.itemsList();
    await _runQuery();
  }

  Future<void> _refreshMembers() async {
    members = await handle.membersList();
    await _reconcilePending();
  }

  /// Accepted devices not heard from yet, as base64 ids. A join that never
  /// completes would otherwise look like a working one.
  Set<String>? _pendingMembers;

  bool isPendingMember(Uint8List deviceId) => _pendingMembers?.contains(_cacheKey(deviceId)) ?? false;

  Future<Set<String>> _loadPending() async {
    final cached = _pendingMembers;
    if (cached != null) return cached;
    final prefs = await SharedPreferences.getInstance();
    return _pendingMembers = (prefs.getStringList(_pendingMembersKey) ?? const []).toSet();
  }

  Future<void> _savePending() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setStringList(_pendingMembersKey, (_pendingMembers ?? {}).toList());
  }

  Future<void> _reconcilePending() async {
    final pending = await _loadPending();
    if (pending.isEmpty) return;
    final before = pending.length;
    final present = {for (final m in members) _cacheKey(m.deviceId): m.deviceId};
    for (final key in pending.toList()) {
      final id = present[key];
      if (id == null || await handle.memberHeardFrom(deviceId: id)) pending.remove(key);
    }
    if (pending.length != before) await _savePending();
  }

  Future<void> _markPending(Uint8List deviceId) async {
    (await _loadPending()).add(_cacheKey(deviceId));
    await _savePending();
    _watchPending();
  }

  Timer? _pendingTimer;

  /// The join announcement sits unread in the mailbox while background sync
  /// is off, so poll while any device is pending.
  void _watchPending() {
    if (_pendingTimer != null || !(_pendingMembers?.isNotEmpty ?? false)) return;
    _pendingTimer = Timer.periodic(const Duration(seconds: 3), (_) async {
      final pending = _pendingMembers;
      if (_handle == null || pending == null || pending.isEmpty) {
        _pendingTimer?.cancel();
        _pendingTimer = null;
        return;
      }
      try {
        await _handle!.syncNow();
        await _refreshMembers();
      } catch (_) {
        return; // Relay trouble shows up elsewhere; keep trying.
      }
      notifyListeners();
    });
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

  /// Obvious URLs become links, since some apps share them as plain text.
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

  /// Last write wins. Keeps the content type. False if the item is gone.
  Future<bool> editTextItem(Uint8List id, String text) => _guarded(() async {
    final view = await handle.itemEdit(id: id, payload: Uint8List.fromList(utf8.encode(text)));
    return view != null;
  });

  Future<void> removeItem(Uint8List id) => _guarded(() => handle.itemRemove(id: id));

  Future<Uint8List?> attachmentBytes(Uint8List id) => _guarded(() async {
    final key = _cacheKey(id);
    final cached = _attachmentCache[key];
    if (cached != null) return cached;
    try {
      final bytes = await handle.itemGetAttachment(id: id);
      if (bytes != null) _attachmentCache[key] = bytes;
      return bytes;
    } finally {
      // Downloads get no ItemUpsert, so nothing else clears their progress.
      _clearProgress(key);
    }
  });

  /// A cache miss still decrypts the full attachment.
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

  /// Doesn't generate a thumbnail on a miss.
  Future<Uint8List?> cachedThumbnail(Uint8List id) => _cachedThumbnail(_cacheKey(id));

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
      // Best-effort.
    }
  }

  Future<void> _deleteThumbnailFile(String key) async {
    final file = _thumbnailDiskFile(key);
    if (file == null) return;
    try {
      if (await file.exists()) await file.delete();
    } catch (_) {
      // Best-effort.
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
    // Width only, to keep the aspect ratio.
    final codec = await ui.instantiateImageCodec(bytes, targetWidth: maxDimension, allowUpscaling: false);
    final frame = await codec.getNextFrame();
    final data = await frame.image.toByteData(format: ui.ImageByteFormat.png);
    frame.image.dispose();
    return data!.buffer.asUint8List();
  }

  /// For APIs that need a file path. `contentType` holds the original file name.
  /// Plaintext on disk: callers must pass the path to [releaseAttachmentTempFile].
  Future<String?> attachmentTempFilePath(ItemView item) => _guarded(() async {
    final bytes = await attachmentBytes(item.id);
    if (bytes == null) return null;
    final dir = await getTemporaryDirectory();
    final name = item.contentType.isNotEmpty ? item.contentType : 'attachment';
    final file = File('${dir.path}/$_tempFilePrefix${_cacheKey(item.id).replaceAll('/', '_')}_$name');
    // Held before writing, so a concurrent release can't delete it mid-write.
    _tempFileHolders.update(file.path, (n) => n + 1, ifAbsent: () => 1);
    try {
      if (!await file.exists() || await file.length() != bytes.length) {
        await file.writeAsBytes(bytes, flush: true);
      }
    } catch (_) {
      releaseAttachmentTempFile(file.path);
      rethrow;
    }
    return file.path;
  });

  /// Deletes the file once nothing holds it. Sync, so a new holder can't see
  /// it half-deleted. Leftovers (e.g. still open on Windows) go at next start.
  void releaseAttachmentTempFile(String path) {
    final holders = (_tempFileHolders[path] ?? 1) - 1;
    if (holders > 0) {
      _tempFileHolders[path] = holders;
      return;
    }
    _tempFileHolders.remove(path);
    try {
      File(path).deleteSync();
    } catch (_) {
      // Best-effort.
    }
  }

  Future<void> _purgeTempFiles() async {
    try {
      final dir = await getTemporaryDirectory();
      await for (final entity in dir.list()) {
        final name = entity.uri.pathSegments.last;
        if (entity is File && name.startsWith(_tempFilePrefix) && !_tempFileHolders.containsKey(entity.path)) {
          await entity.delete();
        }
      }
    } catch (e) {
      debugPrint('_purgeTempFiles: $e');
    }
  }

  Future<Uint8List> pairingRequestBytes() => _guarded(() => handle.pairingRequestBytes());

  /// Also re-announces every item: the relay keeps only a short buffer, so
  /// the new device would miss older ones.
  Future<PairAcceptResult> pairingAccept(Uint8List requestBytes) => _guarded(() async {
    final result = await handle.pairingAccept(requestBytes: requestBytes);
    if (result.deviceId.isNotEmpty) await _markPending(Uint8List.fromList(result.deviceId));
    await _refreshMembers();
    notifyListeners();
    if (hasRelay) unawaited(resyncAll().then((_) {}, onError: (_) {}));
    return result;
  });

  /// Adopts the group's relay from the response, since devices on different
  /// relays can't sync.
  Future<void> pairingApplyResponse(Uint8List responseBytes, {String? relayUrl, String? relayPassphrase}) => _guarded(
    () async {
      await handle.pairingApplyResponse(responseBytes: responseBytes);
      if (relayUrl != null &&
          (relayUrl != await _identityStore.relayUrl() || relayPassphrase != await _identityStore.relayPassphrase())) {
        await _identityStore.saveRelayUrl(relayUrl);
        await _identityStore.saveRelayPassphrase(relayPassphrase);
        await reopen();
      } else {
        await Future.wait([_refreshItems(), _refreshMembers()]);
      }
      // After any relay switch above, so it goes out on the group's relay.
      try {
        await handle.pairingAnnounce();
      } catch (_) {}
      if (lifecycle == StashLifecycle.joining) {
        await _completeJoin();
      } else {
        notifyListeners();
      }
    },
  );

  /// Null means nothing has arrived yet. Callers poll.
  Future<Uint8List?> pairingPollResponse() => _guarded(() => handle.pairingPollResponse());

  Future<void> removeMember(Uint8List deviceId) => _guarded(() => handle.memberRemove(deviceId: deviceId));

  String? nicknameFor(Uint8List deviceId) => _deviceNicknames[_cacheKey(deviceId)];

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

  /// For newly joined devices. Also retries failed blob uploads.
  Future<int> resyncAll() => _guarded(() async => (await handle.resyncAll()).toInt());

  Future<void> retrySyncItem(Uint8List id) => _guarded(() => handle.itemRetrySync(id: id));

  Future<SyncSummaryView> syncNow() => _guarded(() async {
    syncing = true;
    notifyListeners();
    try {
      final summary = await handle.syncNow();
      lastSyncSummary = summary;
      lastSyncAt = DateTime.now();
      if (summary.applied > BigInt.zero) await Future.wait([_refreshItems(), _refreshMembers()]);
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

  Future<String?> relayPassphrase() => _identityStore.relayPassphrase();

  /// Reopens the stash so the change applies now.
  Future<void> setRelay({required String? url, required String? passphrase}) async {
    await _identityStore.saveRelayUrl(url);
    await _identityStore.saveRelayPassphrase(passphrase);
    await reopen();
  }

  /// Mobile OSes cut network access for backgrounded apps, so polling then
  /// only produces errors. The loop stops while paused and restarts on resume,
  /// polling once right away.
  bool _syncPausedInBackground = false;

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (kIsWeb || !(Platform.isAndroid || Platform.isIOS)) return;
    switch (state) {
      case AppLifecycleState.paused:
        unawaited(_pauseBackgroundSync());
      case AppLifecycleState.resumed:
        unawaited(_resumeBackgroundSync());
      default:
        break;
    }
  }

  Future<void> _pauseBackgroundSync() async {
    if (!hasHandle || !backgroundSyncOn || _syncPausedInBackground) return;
    _syncPausedInBackground = true;
    try {
      await handle.syncStop();
    } catch (e) {
      debugPrint('_pauseBackgroundSync: $e');
    }
  }

  Future<void> _resumeBackgroundSync() async {
    if (!_syncPausedInBackground) return;
    _syncPausedInBackground = false;
    syncError = null;
    notifyListeners();
    if (!hasHandle || !backgroundSyncOn) return;
    try {
      await handle.syncStart(directListenAddr: null);
    } on ApiError catch (e) {
      lastError = e.message;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _eventSub?.cancel();
    _queryDebounce?.cancel();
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
