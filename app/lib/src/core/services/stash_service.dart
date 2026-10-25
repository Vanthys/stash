import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show PlatformException;
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../utils/describe_error.dart';
import 'app_log.dart';
import 'devices_model.dart';
import 'identity_store.dart';
import 'items_model.dart';
import 'sync_model.dart';
import 'transfer_progress.dart';

export 'devices_model.dart';
export 'item_query.dart';
export 'items_model.dart';
export 'sync_model.dart';
export 'transfer_progress.dart';

enum StashLifecycle {
  loading,

  needsOnboarding,

  /// Unpaired stash created to join a group. Persisted so a killed app
  /// resumes the join instead of leaving a lone stash.
  joining,

  ready,
}

/// The open stash: its handle, lifecycle, relay settings, and joining a
/// group. Items, sync and devices live in their own models, which this owns
/// and feeds with events.
class StashService extends ChangeNotifier {
  StashService() {
    items = ItemsModel(this);
    sync = SyncModel(this);
    devices = DevicesModel(this, _identityStore);
  }

  final IdentityStore _identityStore = IdentityStore();

  late final ItemsModel items;
  late final SyncModel sync;
  late final DevicesModel devices;

  static const _joinPendingKey = 'stash.join_pending';

  StashLifecycle lifecycle = StashLifecycle.loading;
  StashHandle? _handle;
  StashHandle get handle => _handle!;

  /// False while detached. Timers that can outlive their screen must check this before using [handle].
  bool get hasHandle => _handle != null;

  Uint8List? ownDeviceId;
  bool hasRelay = false;

  /// Another device removed this one. Nothing syncs until local data is reset.
  bool removedFromGroup = false;

  /// Why a stored identity failed to open. Shown on onboarding next to reset.
  String? bootstrapError;

  /// One-shot toast for outcomes that land while the causing screen is replaced.
  String? pendingNotice;

  String? takeNotice() {
    final notice = pendingNotice;
    pendingNotice = null;
    return notice;
  }

  StreamSubscription<StashEvent>? _eventSub;

  Future<String> dataDirPath() => _identityStore.dataDir();

  Future<void> bootstrap() async {
    sync.observeAppLifecycle();
    unawaited(items.purgeTempFiles());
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
      _bootstrapFresh(
        StashHandle.createNew,
        relayUrl: relayUrl,
        relayPassphrase: relayPassphrase,
      );

  Future<void> startUnpairedStash({
    String? relayUrl,
    String? relayPassphrase,
  }) => _bootstrapFresh(
    StashHandle.startUnpaired,
    relayUrl: relayUrl,
    relayPassphrase: relayPassphrase,
    joining: true,
  );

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
    await _identityStore.save(
      StoredIdentity(generated.ed25519Seed, generated.x25519Secret),
    );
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
      await sync.clearStored();
      await devices.clearStored();
    });
    // `wipeAll` deletes secrets first, so the next launch starts clean anyway.
    await step('wipe', _identityStore.wipeAll);
    await step('temp files', items.purgeTempFiles);
    bootstrapError = failure == null
        ? null
        : 'Some local files could not be deleted: $failure';
    lifecycle = StashLifecycle.needsOnboarding;
    notifyListeners();
  }

  /// Background sync must be stopped explicitly, or the Rust loop keeps
  /// polling until finalization.
  Future<void> _detach() async {
    final handle = _handle;
    _handle = null;
    // Not awaited: cancelling this subscription can hang.
    final sub = _eventSub;
    _eventSub = null;
    if (sub != null) {
      unawaited(
        sub.cancel().then(
          (_) {},
          onError: (Object e) => debugPrint('_detach: event cancel failed: $e'),
        ),
      );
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
    removedFromGroup = false;
    items.detach();
    sync.detach();
    devices.detach();
  }

  Future<void> _attach(StashHandle handle, {bool joining = false}) async {
    _handle = handle;
    hasRelay = await _identityStore.relayUrl() != null;
    ownDeviceId = await handle.ownDeviceId();
    removedFromGroup = await handle.isRemoved();
    await Future.wait([items.attach(), devices.attach()]);
    _eventSub = handle.subscribeEvents().listen(_onEvent);
    await sync.attach();
    lifecycle = joining ? StashLifecycle.joining : StashLifecycle.ready;
    notifyListeners();
  }

  Future<void> refreshAll() =>
      Future.wait([items.refresh(), devices.refresh()]);

  void _onEvent(StashEvent event) {
    switch (event) {
      case StashEvent_ItemUpsert(:final field0):
        items.onUpsert(field0);
      case StashEvent_ItemRemoved(:final id):
        items.onRemoved(id);
      case StashEvent_TransferProgress(
        :final itemId,
        :final direction,
        :final sentBytes,
        :final totalBytes,
      ):
        items.onProgress(
          itemId,
          TransferProgressInfo(
            direction: direction,
            sentBytes: sentBytes.toInt(),
            totalBytes: totalBytes.toInt(),
          ),
        );
      case StashEvent_MemberJoined(:final field0):
        devices.onJoined(field0);
      case StashEvent_MemberLeft(:final deviceId):
        devices.onLeft(deviceId);
      case StashEvent_EpochChanged():
        // Always accompanies a MemberLeft.
        break;
      case StashEvent_SyncError(:final message):
        sync.onError(message);
      case StashEvent_SyncCompleted(:final path, :final summary):
        sync.onCompleted(path, summary);
      case StashEvent_RemovedFromGroup():
        AppLog.instance.warning('this device was removed from the stash');
        removedFromGroup = true;
        notifyListeners();
    }
  }

  // --- Joining a group -----------------------------------------------------

  Future<Uint8List> pairingRequestBytes() => handle.pairingRequestBytes();

  /// Null means nothing has arrived yet. Callers poll.
  Future<Uint8List?> pairingPollResponse() => handle.pairingPollResponse();

  /// Adopts the group's relay from the response, since devices on different
  /// relays can't sync.
  Future<void> pairingApplyResponse(
    Uint8List responseBytes, {
    String? relayUrl,
    String? relayPassphrase,
  }) async {
    await handle.pairingApplyResponse(responseBytes: responseBytes);
    if (relayUrl != null &&
        (relayUrl != await _identityStore.relayUrl() ||
            relayPassphrase != await _identityStore.relayPassphrase())) {
      await _identityStore.saveRelayUrl(relayUrl);
      await _identityStore.saveRelayPassphrase(relayPassphrase);
      await reopen();
    } else {
      await refreshAll();
    }
    // After any relay switch above, so it goes out on the group's relay.
    try {
      await handle.pairingAnnounce();
    } catch (_) {}
    if (lifecycle == StashLifecycle.joining) await _completeJoin();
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
        await sync.setBackgroundSync(true);
      } catch (_) {}
      unawaited(sync.syncNow().then((_) {}, onError: (_) {}));
    }
  }

  // --- Relay ---------------------------------------------------------------

  Future<String?> relayUrl() => _identityStore.relayUrl();

  Future<String?> relayPassphrase() => _identityStore.relayPassphrase();

  /// Reopens the stash so the change applies now.
  Future<void> setRelay({
    required String? url,
    required String? passphrase,
  }) async {
    await _identityStore.saveRelayUrl(url);
    await _identityStore.saveRelayPassphrase(passphrase);
    await reopen();
  }

  @override
  void dispose() {
    _eventSub?.cancel();
    items.dispose();
    sync.dispose();
    devices.dispose();
    super.dispose();
  }
}
