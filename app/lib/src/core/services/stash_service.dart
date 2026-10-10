// Wraps the generated FRB bindings (`../../rust/api.dart`) and the identity
// bookkeeping (`identity_store.dart`) into the single reactive object every
// page listens to. Nothing in `features/` talks to `StashHandle` or
// `IdentityStore` directly — this is the one seam.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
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

  /// A stash is open but unpaired, created specifically to join an existing
  /// group: show the "Join a stash" flow until pairing succeeds (or is
  /// cancelled). Persisted (see `_joinPendingKey`), so an app killed mid-join
  /// comes back here rather than into a lone, never-syncing stash.
  joining,

  /// A stash is open and `handle` is usable.
  ready,
}

class StashService extends ChangeNotifier {
  final IdentityStore _identityStore = IdentityStore();

  static const _backgroundSyncKey = 'stash.background_sync_enabled';
  static const _viewSortKey = 'stash.view_sort';
  static const _viewGroupKey = 'stash.view_group';
  static const _joinPendingKey = 'stash.join_pending';
  static const _pendingMembersKey = 'stash.pending_members';

  StashLifecycle lifecycle = StashLifecycle.loading;
  StashHandle? _handle;
  StashHandle get handle => _handle!;

  /// Where this device's stash files live — for the Debug screen.
  Future<String> dataDirPath() => _identityStore.dataDir();

  /// False while detached (reset/cancelled join) — timers that outlive their
  /// screen for a frame must check this instead of touching [handle].
  bool get hasHandle => _handle != null;

  Uint8List? ownDeviceId;
  List<ItemView> items = [];

  /// The current version of item `id`, or `null` if it's no longer in the
  /// list — for screens that hold an `ItemView` snapshot but need to follow
  /// edits and removals (local or from another device).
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

  /// The dashboard's current search/filter/grouping (see [setQuery]) and
  /// what it matched — evaluated Rust-side (`items_query`), so Home only
  /// renders [results]. [items] stays the full, unfiltered list.
  ItemQuery query = defaultQuery;
  List<ItemGroup> results = [];

  /// Whether [query] narrows the item set at all (sorting and grouping
  /// don't) — Home uses it to tell "no matches" from "nothing yet".
  bool get isFiltering => query.text.trim().isNotEmpty || query.kinds.isNotEmpty || query.unsyncedOnly;

  Timer? _queryDebounce;
  int _queryGeneration = 0;

  /// Replaces [query]. Typing passes `debounce: true` so every keystroke
  /// doesn't cross the FFI; chip/menu changes apply at once.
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

  /// Changes how results are ordered/sectioned — a remembered view
  /// preference (unlike the filters in [query], which reset with search).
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

  Future<void> _runQuery() async {
    if (!hasHandle) return;
    final generation = ++_queryGeneration;
    final groups = await handle.itemsQuery(
      query: query,
      utcOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
    );
    // A newer query (or item change) already superseded this one.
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

  /// Whether this device has a relay configured at all. Without one, nothing
  /// syncs — Home shows a persistent banner rather than leaving every
  /// failure silent.
  bool hasRelay = false;

  /// The last background-poll failure (`StashEvent.syncError`), kept apart
  /// from `lastError` so a later successful poll can clear exactly it.
  String? syncError;

  /// Set when `bootstrap()` found a stored identity but failed to actually
  /// open the stash (e.g. a local store from before an incompatible format
  /// change, a missing storage key, or an unavailable system keyring).
  /// `null` in every other case, including a completely fresh install.
  /// Surfaced by [OnboardingPage] together with "Reset local data" (see
  /// `resetLocalData`), so a failure here reads as an explained, recoverable
  /// fallback rather than the app silently forgetting an existing stash.
  String? bootstrapError;

  StreamSubscription<StashEvent>? _eventSub;

  /// Decrypted attachment bytes, keyed by the item id's base64 — fetched
  /// once per item and reused for every card rebuild/scroll instead of
  /// re-pulling (and re-decrypting) the whole file from disk every time.
  /// Unbounded: fine for a personal stash's item count, not for a huge one.
  final Map<String, Uint8List> _attachmentCache = {};
  /// A one-shot message for the next screen to show as a toast (see
  /// `takeNotice`) — for outcomes that happen while the screen that caused
  /// them is being swapped out, like finishing a join.
  String? pendingNotice;

  String? takeNotice() {
    final notice = pendingNotice;
    pendingNotice = null;
    return notice;
  }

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
      // A stored identity that fails to actually open (corrupt/incompatible
      // local store, wrong or missing storage key, keyring unavailable, ...)
      // must not crash or hang the app on launch — fall back to onboarding
      // with the reason attached (see `bootstrapError`'s doc).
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

  /// Closes the running handle and opens the same stash again — so relay
  /// settings changes take effect immediately instead of on next launch
  /// (a `StashHandle`'s relay client is fixed at construction).
  Future<void> reopen() async {
    final identity = await _identityStore.read();
    if (identity == null || _handle == null) return;
    final wasJoining = lifecycle == StashLifecycle.joining;
    await _detach();
    await _attach(await _openExisting(identity), joining: wasJoining);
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

  /// Starts an unpaired stash to join an existing group — lands in
  /// `StashLifecycle.joining` (the pairing flow) rather than Home.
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
    // Whatever was there before (a failed earlier attempt, an incompatible
    // old store) must not leak into the new stash — e.g. a stale
    // `membership.sqlite3` would carry a previous identity in as a ghost
    // member. Only ever reached from onboarding, i.e. with no usable stash.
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
    // Persisted only once the stash actually exists, so a failed create
    // doesn't leave an identity behind that the next launch tries to open.
    await _identityStore.save(StoredIdentity(generated.ed25519Seed, generated.x25519Secret));
    await _identityStore.saveRelayUrl(relayUrl);
    await _identityStore.saveRelayPassphrase(relayPassphrase);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_joinPendingKey, joining);
    bootstrapError = null;
    await _attach(handle, joining: joining);
  }

  /// Abandons an in-progress "join a stash" attempt (`lifecycle ==
  /// joining`) — undoes the local single-device setup `startUnpairedStash()`
  /// created, so backing out of pairing doesn't leave a lone, ungrouped
  /// stash behind. Only meaningful before pairing succeeds.
  Future<void> cancelJoinAttempt() => resetLocalData();

  /// Wipes this device's stash entirely — identity, keys, relay settings,
  /// local items — and returns to onboarding. For a paired device, items
  /// come back from the rest of the group after pairing again; for an
  /// unpaired or unopenable one, it's the only way forward.
  Future<void> resetLocalData() async {
    String? failure;
    // Nothing below may stop the reset from reaching onboarding — a stuck
    // join screen with no way out is worse than a leftover file. Each step
    // is bounded too, so a hang (locked keyring, wedged FFI call) can't
    // block it either; the step name is logged to show where one stalls.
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
    // Secrets are deleted first inside `wipeAll`, so even if it fails the
    // next launch starts clean; just say what couldn't be deleted.
    await step('wipe', _identityStore.wipeAll);
    bootstrapError = failure == null ? null : 'Some local files could not be deleted: $failure';
    lifecycle = StashLifecycle.needsOnboarding;
    notifyListeners();
  }

  /// Stops and drops the running handle and every bit of state derived from
  /// it. Background sync must be stopped explicitly — merely dropping the
  /// Dart reference leaves the Rust loop polling until finalization.
  Future<void> _detach() async {
    final handle = _handle;
    _handle = null;
    _pendingTimer?.cancel();
    _pendingTimer = null;
    _pendingMembers = null;
    // Not awaited: cancelling the Rust-backed event stream's subscription
    // has been seen never completing (reset stuck on "Join a stash"), and
    // nothing here depends on it finishing — the listener is dropped and the
    // handle below is disposed regardless.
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
    syncing = false;
    lastError = null;
    syncError = null;
    _attachmentCache.clear();
    _thumbnailCache.clear();
    _deviceNicknames.clear();
    transferProgress.clear();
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
    lifecycle = joining ? StashLifecycle.joining : StashLifecycle.ready;
    notifyListeners();
  }

  /// Leaves `StashLifecycle.joining` once pairing has succeeded: turns on
  /// background sync (a freshly joined device otherwise receives nothing
  /// until someone remembers to pull) and kicks off a first sync to fetch
  /// what the group re-announced on accept.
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
        // The transfer this progress described just finished (either way —
        // `field0.synced` says which) and always fires an `ItemUpsert`
        // right after, so this is the reliable point to clear it.
        transferProgress.remove(_cacheKey(field0.id));
        _rerunQuery();
      case StashEvent_ItemRemoved(:final id):
        items.removeWhere((i) => _bytesEqual(i.id, id));
        _attachmentCache.remove(_cacheKey(id));
        _thumbnailCache.remove(_cacheKey(id));
        transferProgress.remove(_cacheKey(id));
        unawaited(_deleteThumbnailFile(_cacheKey(id)));
        _rerunQuery();
      case StashEvent_TransferProgress(:final itemId, :final direction, :final sentBytes, :final totalBytes):
        transferProgress[_cacheKey(itemId)] = TransferProgressInfo(
          direction: direction,
          sentBytes: sentBytes.toInt(),
          totalBytes: totalBytes.toInt(),
        );
      case StashEvent_MemberJoined(:final field0):
        AppLog.instance.info('member joined: ${_cacheKey(Uint8List.fromList(field0.deviceId)).substring(0, 8)}');
        if (!members.any((m) => _bytesEqual(m.deviceId, field0.deviceId))) {
          members.add(field0);
        }
      case StashEvent_MemberLeft(:final deviceId):
        AppLog.instance.info('member left: ${_cacheKey(Uint8List.fromList(deviceId)).substring(0, 8)}');
        members.removeWhere((m) => _bytesEqual(m.deviceId, deviceId));
      case StashEvent_EpochChanged():
        // Nothing to show for this on its own — it always rides alongside a
        // MemberLeft the UI already reacted to (see `member_remove`).
        break;
      case StashEvent_SyncError(:final message):
        // The same failure repeats on every poll; only rebuild on a change.
        if (message == syncError) return;
        syncError = message;
        AppLog.instance.warning('sync error: $message');
      case StashEvent_SyncCompleted(:final path, :final summary):
        syncError = null;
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
    await _runQuery();
  }

  Future<void> _refreshMembers() async {
    members = await handle.membersList();
    await _reconcilePending();
  }

  /// Devices this one accepted that haven't made contact yet (base64 ids).
  /// Accepting adds a device to the group immediately, so a join that never
  /// completes would otherwise look identical to a working one. Persisted so
  /// the badge survives a restart; a device leaves the set once it's been
  /// heard from (it announces itself right after joining) or was removed.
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

  /// While any accepted device hasn't been heard from, pull the mailbox
  /// ourselves every few seconds — the announcement is just another mailbox
  /// message, and without this it would sit unread whenever background sync
  /// is off (the default), leaving the device "pending" for good.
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

  /// Replaces a note's text in place (same id, so every device converges on
  /// the newest version — last write wins, no merging). Unlike `addTextItem`
  /// this never reclassifies: the item keeps its content type. Returns
  /// `false` if the item is gone (e.g. removed on another device meanwhile).
  Future<bool> editTextItem(Uint8List id, String text) => _guarded(() async {
    final view = await handle.itemEdit(id: id, payload: Uint8List.fromList(utf8.encode(text)));
    return view != null;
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
  /// returns the response bytes plus whether relay delivery worked. Also
  /// re-announces every existing item in the background: the relay only
  /// keeps a short ring buffer, so without this the new device would never
  /// see anything added before it joined.
  Future<PairAcceptResult> pairingAccept(Uint8List requestBytes) => _guarded(() async {
    final result = await handle.pairingAccept(requestBytes: requestBytes);
    if (result.deviceId.isNotEmpty) await _markPending(Uint8List.fromList(result.deviceId));
    await _refreshMembers();
    notifyListeners();
    if (hasRelay) unawaited(resyncAll().then((_) {}, onError: (_) {}));
    return result;
  });

  /// New-device side of pairing — adopts the response's membership + epoch.
  /// `relayUrl`/`relayPassphrase` come from the response envelope (see
  /// `PairEnvelope`): when they differ from this device's own settings, the
  /// group's relay is adopted, since a device on a different relay can never
  /// sync with the group.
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

  Future<String?> relayPassphrase() => _identityStore.relayPassphrase();

  /// Saves new relay settings (`null` URL = purely local use, `null`
  /// passphrase = public relay) and reopens the stash so they apply now.
  Future<void> setRelay({required String? url, required String? passphrase}) async {
    await _identityStore.saveRelayUrl(url);
    await _identityStore.saveRelayPassphrase(passphrase);
    await reopen();
  }

  @override
  void dispose() {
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
