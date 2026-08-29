// Wraps the generated FRB bindings (`../../rust/api.dart`) and the identity
// bookkeeping (`identity_store.dart`) into the single reactive object every
// page listens to. Nothing in `features/` talks to `StashHandle` or
// `IdentityStore` directly — this is the one seam.
import 'dart:async';

import 'package:flutter/foundation.dart';

import '../../rust/api.dart';
import 'identity_store.dart';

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

  StreamSubscription<StashEvent>? _eventSub;

  /// Reads the stored identity (if any) and opens the existing stash, or
  /// leaves `lifecycle == needsOnboarding` for the caller to show onboarding.
  Future<void> bootstrap() async {
    final identity = await _identityStore.read();
    if (identity == null) {
      lifecycle = StashLifecycle.needsOnboarding;
      notifyListeners();
      return;
    }
    final dataDir = await _identityStore.dataDir();
    final relayUrl = await _identityStore.relayUrl();
    final handle = await StashHandle.open(
      ed25519Seed: identity.ed25519Seed,
      x25519Secret: identity.x25519Secret,
      dataDir: dataDir,
      relayUrl: relayUrl,
    );
    await _attach(handle);
  }

  Future<void> createNewStash() => _bootstrapFresh(StashHandle.createNew);

  Future<void> startUnpairedStash() => _bootstrapFresh(StashHandle.startUnpaired);

  Future<void> _bootstrapFresh(
    Future<StashHandle> Function({
      required List<int> ed25519Seed,
      required List<int> x25519Secret,
      required String dataDir,
      required String relayUrl,
    })
    constructor,
  ) async {
    final generated = await StashHandle.generateIdentity();
    await _identityStore.save(StoredIdentity(generated.ed25519Seed, generated.x25519Secret));
    final dataDir = await _identityStore.dataDir();
    final relayUrl = await _identityStore.relayUrl();
    final handle = await constructor(
      ed25519Seed: generated.ed25519Seed,
      x25519Secret: generated.x25519Secret,
      dataDir: dataDir,
      relayUrl: relayUrl,
    );
    await _attach(handle);
  }

  Future<void> _attach(StashHandle handle) async {
    _handle = handle;
    ownDeviceId = await handle.ownDeviceId();
    await Future.wait([_refreshItems(), _refreshMembers()]);
    _eventSub = handle.subscribeEvents().listen(_onEvent);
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
      case StashEvent_ItemRemoved(:final id):
        items.removeWhere((i) => _bytesEqual(i.id, id));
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

  Future<void> addTextItem(String text) => _guarded(() async {
    await handle.itemAdd(contentType: 'text/plain', payload: Uint8List.fromList(text.codeUnits));
  });

  Future<void> addLinkItem(String url) => _guarded(() async {
    await handle.itemAdd(contentType: 'text/uri-list', payload: Uint8List.fromList(url.codeUnits));
  });

  Future<void> addFileItem({required String mimeType, required String fileName, required Uint8List bytes}) =>
      _guarded(() async {
        await handle.itemAddAttachment(contentType: fileName, mimeType: mimeType, plaintext: bytes);
      });

  Future<void> removeItem(Uint8List id) => _guarded(() => handle.itemRemove(id: id));

  Future<Uint8List?> attachmentBytes(Uint8List id) => _guarded(() => handle.itemGetAttachment(id: id));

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

  Future<void> removeMember(Uint8List deviceId) => _guarded(() => handle.memberRemove(deviceId: deviceId));

  /// Re-broadcasts every active item, for a device that just joined the
  /// group after some items already existed (see `resync_all`'s doc on the
  /// Rust side). Returns how many items were re-sent.
  Future<int> resyncAll() => _guarded(() async => (await handle.resyncAll()).toInt());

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
  });

  Future<String> relayUrl() => _identityStore.relayUrl();

  /// Persists a new relay URL. Takes effect the next time the stash is
  /// opened (the running `StashHandle` already has its `MailboxClient`
  /// fixed) — deliberately not a live-reconnect, to keep this simple.
  Future<void> setRelayUrl(String url) => _identityStore.saveRelayUrl(url);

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
