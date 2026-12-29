import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show PlatformException;
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../../rust_api.dart' as rust show protocolVersion;
import '../utils/describe_error.dart';
import 'app_log.dart';
import 'devices_model.dart';
import 'identity_store.dart';
import 'items_model.dart';
import 'nearby_model.dart';
import 'sync_model.dart';
import 'transfer_progress.dart';

export 'devices_model.dart';
export 'item_query.dart';
export 'items_model.dart';
export 'nearby_model.dart';
export 'stash_types.dart';
export 'sync_model.dart';
export 'transfer_progress.dart';

enum StashLifecycle {
  loading,

  needsOnboarding,

  /// Unpaired stash created to join a group, next to any stash this device
  /// had, which it replaces only once the join completes. Persisted so a
  /// killed app resumes the join.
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
    nearby = NearbyModel(this);
  }

  final IdentityStore _identityStore = IdentityStore();

  /// Where the open stash keeps its keys and files. Null while detached.
  StashSlot? _slot;

  late final ItemsModel items;
  late final SyncModel sync;
  late final DevicesModel devices;
  late final NearbyModel nearby;

  /// Set by older versions, which joined in the main slot.
  static const _joinPendingKey = 'stash.join_pending';

  StashLifecycle lifecycle = StashLifecycle.loading;
  StashHandle? _handle;
  StashHandle get handle => _handle!;

  /// False while detached. Timers that can outlive their screen must check this before using [handle].
  bool get hasHandle => _handle != null;

  String? ownDeviceId;

  /// Null means no relay.
  String? relayUrl;

  bool get hasRelay => relayUrl != null;

  /// Another device removed this one. Nothing syncs until local data is reset.
  bool removedFromGroup = false;

  /// The wire protocol version, for display. Null until loaded, and where
  /// the Rust library isn't, as in widget tests.
  int? protocolVersion;

  /// Why a stored identity failed to open. Shown on onboarding next to reset.
  String? bootstrapError;

  /// Set while onboarding offers to add a device to the stash it just created.
  bool addingFirstDevice = false;

  void finishOnboarding() {
    addingFirstDevice = false;
    notifyListeners();
  }

  /// One-shot toast for outcomes that land while the causing screen is replaced.
  String? pendingNotice;

  String? takeNotice() {
    final notice = pendingNotice;
    pendingNotice = null;
    return notice;
  }

  StreamSubscription<StashEvent>? _eventSub;
  StreamSubscription<RustLogLine>? _rustLogSub;

  Future<String> dataDirPath() async =>
      (_slot ?? await _identityStore.active()).dataDir();

  Future<void> bootstrap() async {
    _rustLogSub ??= rustLogStream().listen(
      (line) => AppLog.instance.add(switch (line.level) {
        RustLogLevel.info => LogLevel.info,
        RustLogLevel.warning => LogLevel.warning,
        RustLogLevel.error => LogLevel.error,
      }, line.message),
    );
    unawaited(
      rust.protocolVersion().then((version) {
        protocolVersion = version;
        notifyListeners();
      }, onError: (_) {}),
    );
    sync.observeAppLifecycle();
    unawaited(items.purgeTempFiles());
    await _openStored();
  }

  /// Opens a join in progress, else this device's stash, else onboarding.
  Future<void> _openStored() async {
    try {
      await _identityStore.recover();
      final joining = await _identityStore.joining();
      if (joining != null) {
        final identity = await joining.read();
        if (identity != null) {
          try {
            final handle = await _openExisting(joining, identity);
            await _attach(handle, joining, joining: true);
            return;
          } catch (e) {
            AppLog.instance.warning(
              "couldn't resume joining, dropping the attempt: $e",
            );
          }
        }
        await _identityStore.cancelJoin();
      }
      final active = await _identityStore.active();
      final identity = await active.read();
      if (identity == null) {
        lifecycle = StashLifecycle.needsOnboarding;
        notifyListeners();
        return;
      }
      final handle = await _openExisting(active, identity);
      final prefs = await SharedPreferences.getInstance();
      await _attach(
        handle,
        active,
        joining: prefs.getBool(_joinPendingKey) ?? false,
      );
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

  Future<StashHandle> _openExisting(
    StashSlot slot,
    StoredIdentity identity,
  ) async {
    return StashHandle.open(
      ed25519Seed: identity.ed25519Seed,
      x25519Secret: identity.x25519Secret,
      dataDir: await slot.dataDir(),
      storageKey: await slot.storageKey(),
      relayUrl: await slot.relayUrl(),
      relayPassphrase: await slot.relayPassphrase(),
    );
  }

  /// Replaces any stash this device had. A null `relayUrl` means no relay.
  /// [addDevice] keeps onboarding open to add a first device.
  Future<void> createNewStash({
    String? relayUrl,
    String? relayPassphrase,
    bool lanSync = true,
    bool addDevice = false,
  }) async {
    await _identityStore.cancelJoin();
    // Before attaching, so nothing starts that this stash shouldn't run.
    await sync.startFresh(lanSync: lanSync, backgroundSync: relayUrl != null);
    addingFirstDevice = addDevice;
    try {
      await _bootstrapFresh(
        StashHandle.createNew,
        await _identityStore.active(),
        relayUrl: relayUrl,
        relayPassphrase: relayPassphrase,
      );
    } catch (_) {
      addingFirstDevice = false;
      rethrow;
    }
  }

  /// Starts a join next to any stash this device had, which stays until the
  /// join completes.
  Future<void> startUnpairedStash({
    String? relayUrl,
    String? relayPassphrase,
  }) async => _bootstrapFresh(
    StashHandle.startUnpaired,
    await _identityStore.startJoin(),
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
    constructor,
    StashSlot slot, {
    String? relayUrl,
    String? relayPassphrase,
    bool joining = false,
  }) async {
    // A stash still open here would leak its handle and event stream.
    if (_handle != null) await _detach();
    // Stale files from an earlier attempt would leak in, e.g. an old identity
    // as a ghost member.
    await slot.wipe();
    final generated = await StashHandle.generateIdentity();
    final handle = await constructor(
      ed25519Seed: generated.ed25519Seed,
      x25519Secret: generated.x25519Secret,
      dataDir: await slot.dataDir(),
      storageKey: await slot.storageKey(),
      relayUrl: relayUrl,
      relayPassphrase: relayPassphrase,
    );
    // Saved only after creation so a failed create leaves nothing to reopen.
    await slot.save(
      StoredIdentity(generated.ed25519Seed, generated.x25519Secret),
    );
    await slot.saveRelayUrl(relayUrl);
    await slot.saveRelayPassphrase(relayPassphrase);
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_joinPendingKey);
    if (!joining) bootstrapError = null;
    await _attach(handle, slot, joining: joining);
  }

  /// Drops the join attempt. A stash this device had stays, and opens again.
  Future<void> cancelJoinAttempt() async {
    if (await _identityStore.joining() == null) {
      // An older version's join, in the main slot: nothing else to keep.
      return resetLocalData();
    }
    try {
      await _detach();
    } catch (e) {
      debugPrint('cancelJoinAttempt: detach failed: $e');
    }
    await _identityStore.cancelJoin();
    lifecycle = StashLifecycle.loading;
    notifyListeners();
    await _openStored();
  }

  /// Back from adding a first device: the new stash is still empty.
  Future<void> discardNewStash() => resetLocalData();

  /// Tells the other devices this one is leaving, before [resetLocalData].
  /// Throws if they may not have been told; this device is then still a member.
  Future<void> announceLeave() =>
      handle.leaveStash().timeout(const Duration(seconds: 15));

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
      await items.clearStored();
      await sync.clearStored();
      await devices.clearStored();
    });
    // `wipe` deletes secrets first, so the next launch starts clean anyway.
    await step('wipe', _identityStore.reset);
    await step('temp files', items.purgeTempFiles);
    bootstrapError = failure == null
        ? null
        : 'Some local files could not be deleted: $failure';
    addingFirstDevice = false;
    lifecycle = StashLifecycle.needsOnboarding;
    notifyListeners();
  }

  /// Background sync must be stopped explicitly, or the Rust loop keeps
  /// polling until finalization.
  Future<void> _detach() async {
    final handle = _handle;
    _handle = null;
    _slot = null;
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
      try {
        await handle.lanStop().timeout(const Duration(seconds: 2));
      } catch (e) {
        debugPrint('_detach: lanStop failed: $e');
      }
      handle.dispose();
    }
    ownDeviceId = null;
    removedFromGroup = false;
    items.detach();
    sync.detach();
    devices.detach();
    nearby.detach();
  }

  Future<void> _attach(
    StashHandle handle,
    StashSlot slot, {
    bool joining = false,
  }) async {
    _handle = handle;
    _slot = slot;
    relayUrl = await slot.relayUrl();
    ownDeviceId = await handle.ownDeviceId();
    removedFromGroup = await handle.isRemoved();
    await Future.wait([items.attach(), devices.attach()]);
    _eventSub = handle.subscribeEvents().listen(_onEvent);
    await sync.attach();
    lifecycle = joining ? StashLifecycle.joining : StashLifecycle.ready;
    notifyListeners();
  }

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
            sentBytes: sentBytes,
            totalBytes: totalBytes,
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
      case StashEvent_RelayPassphraseRejected():
        sync.onPassphraseRejected();
      case StashEvent_SyncCompleted(:final path, :final summary):
        sync.onCompleted(path, summary);
        items.onAttachmentSourcesChanged();
      case StashEvent_NearbyChanged():
        unawaited(devices.refresh());
        items.onAttachmentSourcesChanged();
      case StashEvent_NearbyPairablesChanged():
        nearby.onPairablesChanged();
      case StashEvent_NearbyCode(:final code, :final peerName, :final byCode):
        nearby.onCode(code, peerName, byCode: byCode);
      case StashEvent_NearbyWaiting():
        nearby.onWaiting();
      case StashEvent_NearbyJoined(
        :final relayUrl,
        :final relayPassphrase,
        :final byCode,
      ):
        nearby.onJoined();
        unawaited(_finishNearbyJoin(relayUrl, relayPassphrase, byCode: byCode));
      case StashEvent_NearbyAdmitted(:final field0):
        final name = nearby.peerName;
        nearby.onAdmitted();
        unawaited(devices.trackAdmitted(field0.deviceId, suggestedName: name));
      case StashEvent_NearbyFailed(:final reason, :final message):
        nearby.onFailed(reason, message);
      case StashEvent_RemovedFromGroup():
        AppLog.instance.warning('this device was removed from the stash');
        removedFromGroup = true;
        notifyListeners();
    }
  }

  // --- Joining a group -----------------------------------------------------

  Future<Uint8List> pairingRequestBytes() => handle.pairingRequestBytes();

  /// Joins the group in a response code and moves to the inviter's relay,
  /// which the code carries sealed, since devices on different relays can't
  /// sync.
  Future<void> pairingApplyResponse(Uint8List responseBytes) async {
    final joined = await handle.pairingJoin(responseBytes: responseBytes);
    final relayUrl = joined.relayUrl;
    if (relayUrl != null) await _saveRelay(relayUrl, joined.relayPassphrase);
    await devices.refresh();
    if (lifecycle == StashLifecycle.joining) await _completeJoin();
  }

  /// The session already joined and moved to the inviter's relay, if it had
  /// one. [byCode] for a pairing by code, through the relay.
  Future<void> _finishNearbyJoin(
    String? relayUrl,
    String? relayPassphrase, {
    required bool byCode,
  }) async {
    try {
      if (relayUrl != null) await _saveRelay(relayUrl, relayPassphrase);
      await devices.refresh();
      if (lifecycle == StashLifecycle.joining) {
        await _completeJoin(nearby: !byCode);
      }
    } catch (e) {
      AppLog.instance.error('finishing a nearby join: $e');
    }
  }

  /// Replaces the stash this device had, if any, and sets up sync like the
  /// inviting device: background sync with its relay, otherwise a freshly
  /// joined device receives nothing, and LAN sync for a nearby join or
  /// without a relay.
  Future<void> _completeJoin({bool nearby = false}) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_joinPendingKey);
    if (await _identityStore.joining() != null) {
      await _identityStore.commitJoin();
      // Devices the old stash was still waiting for.
      await devices.clearStored();
      bootstrapError = null;
    }
    pendingNotice = 'Joined the stash. Existing items will arrive shortly.';
    // Before going ready: the home page takes the notice once, when it opens.
    final lan = nearby || !hasRelay;
    if (sync.lanSyncOn != lan) {
      try {
        await sync.setLanSync(lan);
      } catch (e) {
        AppLog.instance.warning('LAN sync after joining: $e');
      }
    }
    if (hasRelay) {
      try {
        await sync.setBackgroundSync(true);
      } catch (e) {
        AppLog.instance.error('background sync after joining: $e');
        pendingNotice =
            "Joined the stash, but background sync didn't start: "
            '${describeError(e)}. Turn it on in Settings.';
      }
    }
    lifecycle = StashLifecycle.ready;
    notifyListeners();
    if (hasRelay) {
      unawaited(
        sync.syncNow().then(
          (_) {},
          onError: (Object e) =>
              AppLog.instance.warning('first sync after joining: $e'),
        ),
      );
    }
  }

  // --- Relay ---------------------------------------------------------------

  Future<String?> relayPassphrase() async => _slot?.relayPassphrase();

  /// Applies right away, without reopening the stash. A new relay is
  /// polled, which Settings can turn off.
  Future<void> setRelay({
    required String? url,
    required String? passphrase,
  }) async {
    final hadRelay = hasRelay;
    await handle.setRelay(relayUrl: url, relayPassphrase: passphrase);
    await _saveRelay(url, passphrase);
    sync.onRelayChanged();
    if (url != null && !hadRelay) {
      await sync.setBackgroundSync(true);
    } else if (url == null && sync.backgroundSyncOn) {
      await sync.setBackgroundSync(false);
    }
  }

  Future<void> _saveRelay(String? url, String? passphrase) async {
    final slot = _slot;
    if (slot == null) return;
    await slot.saveRelayUrl(url);
    await slot.saveRelayPassphrase(passphrase);
    relayUrl = url;
    notifyListeners();
  }

  @override
  void dispose() {
    _eventSub?.cancel();
    _rustLogSub?.cancel();
    items.dispose();
    sync.dispose();
    devices.dispose();
    super.dispose();
  }
}
