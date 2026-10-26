import 'dart:async';

import 'package:flutter/foundation.dart';

import '../../rust_api.dart';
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

  /// Also re-announces every item: the relay keeps only a short buffer, so
  /// the new device would miss older ones.
  Future<PairAcceptResult> pairingAccept(Uint8List requestBytes) async {
    final result = await _session.handle.pairingAccept(
      requestBytes: requestBytes,
    );
    if (result.deviceId.isNotEmpty) {
      await _pending.add(result.deviceId);
      _watchPending();
    }
    await refresh();
    return result;
  }

  Future<void> removeMember(String deviceId) =>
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
  /// is off, so poll while any device is pending.
  void _watchPending() {
    if (_pendingTimer != null || _pending.isEmpty) return;
    _pendingTimer = Timer.periodic(const Duration(seconds: 3), (_) async {
      if (!_session.hasHandle || _pending.isEmpty) {
        _pendingTimer?.cancel();
        _pendingTimer = null;
        return;
      }
      try {
        await _session.handle.syncNow();
        await refresh();
      } catch (_) {
        // Relay trouble shows up elsewhere; keep trying.
      }
    });
  }

  @override
  void dispose() {
    _pendingTimer?.cancel();
    super.dispose();
  }
}
