import 'dart:async';

import 'package:flutter/foundation.dart';

import 'app_log.dart';
import 'identity_store.dart';
import 'pending_members.dart';
import 'stash_service.dart';

/// Group members, devices still joining, nicknames, and accepting new devices.
class DevicesModel extends ChangeNotifier {
  DevicesModel(this._session, this._identityStore);

  final StashService _session;
  final IdentityStore _identityStore;

  List<DeviceView> members = [];

  final PendingMembers _pending = PendingMembers();
  Timer? _pendingTimer;

  /// How long to keep checking for pending devices before giving up.
  static const _pendingWatchLimit = Duration(minutes: 10);

  /// Local only, never replicated.
  final Map<String, String> _nicknames = {};

  Future<void> attach() async {
    _nicknames
      ..clear()
      ..addAll(await _identityStore.allDeviceNicknames());
    await refresh();
    _watchPending();
  }

  /// Screens update once the next attach loads new data.
  void detach() {
    _pendingTimer?.cancel();
    _pendingTimer = null;
    _pending.unload();
    members = [];
    _nicknames.clear();
  }

  Future<void> clearStored() => _pending.clearStored();

  Future<void> refresh() async {
    members = await _session.handle.membersList();
    await _pending.reconcile(
      members,
      (id) => _session.handle.memberHeardFrom(deviceId: id),
    );
    notifyListeners();
  }

  void onJoined(DeviceView device) {
    AppLog.instance.info('member joined: ${device.deviceId.substring(0, 8)}');
    if (!members.any((m) => m.deviceId == device.deviceId)) {
      members.add(device);
    }
    notifyListeners();
  }

  void onLeft(String deviceId) {
    AppLog.instance.info('member left: ${deviceId.substring(0, 8)}');
    members.removeWhere((m) => m.deviceId == deviceId);
    notifyListeners();
  }

  /// Accepted devices not heard from yet.
  bool isPendingMember(String deviceId) => _pending.contains(deviceId);

  /// False once checking for pending devices gave up; they then show as not
  /// connected rather than waiting.
  bool get isWatchingPending => _pendingTimer != null;

  /// The request a pending device paired with, to show its code again.
  String? pendingRequestFor(String deviceId) => _pending.requestFor(deviceId);

  /// Also re-announces every item: the relay keeps only a short buffer, so
  /// the new device would miss older ones. Accepting the same request again
  /// sends a fresh response.
  Future<PairAcceptResult> pairingAccept(
    Uint8List requestBytes, {
    String? requestCode,
  }) async {
    final result = await _session.handle.pairingAccept(
      requestBytes: requestBytes,
    );
    if (result.deviceId.isNotEmpty) {
      await _pending.add(result.deviceId, requestCode: requestCode);
      // A new or re-sent response gets the full time to connect.
      _watchPending(restart: true);
    }
    await refresh();
    return result;
  }

  /// A device admitted through nearby pairing: pending until it announces
  /// itself, named as it suggested unless it already has a name.
  Future<void> trackAdmitted(String deviceId, {String? suggestedName}) async {
    final suggested = suggestedName?.trim() ?? '';
    if (nicknameFor(deviceId) == null && suggested.isNotEmpty) {
      await setNickname(deviceId, suggested);
    }
    await _pending.add(deviceId);
    _watchPending(restart: true);
    await refresh();
  }

  /// False if the other devices couldn't be told yet; that's retried with
  /// the next sync.
  Future<bool> removeMember(String deviceId) =>
      _session.handle.memberRemove(deviceId: deviceId);

  String? nicknameFor(String deviceId) => _nicknames[deviceId];

  Future<void> setNickname(String deviceId, String? nickname) async {
    await _identityStore.saveDeviceNickname(deviceId, nickname);
    if (nickname == null || nickname.trim().isEmpty) {
      _nicknames.remove(deviceId);
    } else {
      _nicknames[deviceId] = nickname.trim();
    }
    notifyListeners();
  }

  /// The join announcement sits unread in the mailbox while background sync
  /// is off, so poll while any device is pending, for a while.
  void _watchPending({bool restart = false}) {
    if (restart) {
      _pendingTimer?.cancel();
      _pendingTimer = null;
    }
    if (_pendingTimer != null || _pending.isEmpty) return;
    final until = DateTime.now().add(_pendingWatchLimit);
    var syncing = false;
    _pendingTimer = Timer.periodic(const Duration(seconds: 3), (_) async {
      if (!_session.hasHandle ||
          _pending.isEmpty ||
          DateTime.now().isAfter(until)) {
        _pendingTimer?.cancel();
        _pendingTimer = null;
        notifyListeners();
        return;
      }
      // A slow relay can make a sync outlast the interval.
      if (syncing) return;
      syncing = true;
      try {
        await _session.handle.syncNow();
        await refresh();
      } catch (e) {
        // Relay trouble shows up elsewhere; keep trying.
        AppLog.instance.warning('checking pending devices failed: $e');
      } finally {
        syncing = false;
      }
    });
  }

  @override
  void dispose() {
    _pendingTimer?.cancel();
    super.dispose();
  }
}
