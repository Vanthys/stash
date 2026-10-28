import 'dart:async';

import 'package:flutter/foundation.dart';

import '../../rust_api.dart';
import '../utils/describe_error.dart';
import 'app_log.dart';
import 'multicast_lock.dart';
import 'stash_service.dart';

/// Pairing with a device on the same network. The joining device listens, a
/// member picks it from [pairables], and both show the same 6-digit [code]
/// until their users confirm. Nothing is admitted before both do.
class NearbyModel extends ChangeNotifier {
  NearbyModel(this._session);

  final StashService _session;

  /// Devices waiting to join, while browsing.
  List<PairableView> pairables = [];

  /// Connecting, or waiting for the users to compare the code.
  bool pairing = false;

  /// The code both devices show. Null until both sides exchanged keys.
  int? code;

  /// The name the joining device suggests, on the inviter. Unverified.
  String? peerName;

  /// This device's user confirmed; the other's hasn't yet.
  bool waiting = false;

  /// Why the last pairing ended without one.
  String? failure;

  /// Set when the inviter admitted a device, until [takeAdmitted].
  String? _admittedName;

  bool _listening = false;
  bool _browsing = false;

  /// While joining: shows this device as [name] on invite screens nearby.
  Future<void> listen(String name) async {
    if (_listening) return;
    _listening = true;
    await MulticastLock.acquire();
    try {
      await _session.handle.nearbyListen(name: name);
    } catch (e) {
      AppLog.instance.warning(
        'nearby pairing unavailable: ${describeError(e)}',
      );
    }
  }

  Future<void> stopListening() async {
    if (!_listening) return;
    _listening = false;
    _clearPairing();
    if (_session.hasHandle) await _session.handle.nearbyListenStop();
    await MulticastLock.release();
  }

  /// On the invite screen: looks for devices waiting to join.
  Future<void> browse() async {
    if (_browsing) return;
    _browsing = true;
    await MulticastLock.acquire();
    try {
      await _session.handle.nearbyBrowse();
      await _loadPairables();
    } catch (e) {
      AppLog.instance.warning(
        "can't look for nearby devices: ${describeError(e)}",
      );
    }
  }

  Future<void> stopBrowsing() async {
    if (!_browsing) return;
    _browsing = false;
    pairables = [];
    _clearPairing();
    if (_session.hasHandle) await _session.handle.nearbyBrowseStop();
    await MulticastLock.release();
  }

  Future<void> pair(PairableView device) async {
    pairing = true;
    peerName = device.name;
    failure = null;
    notifyListeners();
    try {
      await _session.handle.nearbyPair(id: device.id);
    } catch (e) {
      _clearPairing();
      failure = describeError(e);
      notifyListeners();
    }
  }

  /// The user saw the same code on both devices.
  Future<void> confirm() => _session.handle.nearbyConfirm();

  /// Tells the other device, and admits nothing.
  Future<void> cancel() async {
    _clearPairing();
    notifyListeners();
    await _session.handle.nearbyCancel();
  }

  /// The name of a device admitted since the last call, once.
  String? takeAdmitted() {
    final name = _admittedName;
    _admittedName = null;
    return name;
  }

  void onPairablesChanged() => unawaited(_loadPairables());

  void onCode(int code, String? peerName) {
    pairing = true;
    this.code = code;
    if (peerName != null) this.peerName = peerName;
    waiting = false;
    failure = null;
    notifyListeners();
  }

  void onWaiting() {
    waiting = true;
    notifyListeners();
  }

  /// The joining device joined; [StashService] finishes the join.
  void onJoined() {
    _clearPairing();
    notifyListeners();
  }

  void onAdmitted() {
    _admittedName = peerName;
    _clearPairing();
    notifyListeners();
  }

  void onFailed(NearbyFailure reason, String? message) {
    _clearPairing();
    failure = switch (reason) {
      NearbyFailure.cancelled => 'The other device cancelled.',
      NearbyFailure.timedOut => 'The code wasn\'t confirmed in time.',
      NearbyFailure.busy =>
        'That device is pairing with another device right now.',
      NearbyFailure.error => 'Pairing failed: ${message ?? 'unknown error'}',
    };
    notifyListeners();
  }

  void detach() {
    for (final held in [_listening, _browsing]) {
      if (held) unawaited(MulticastLock.release());
    }
    _listening = false;
    _browsing = false;
    pairables = [];
    failure = null;
    _admittedName = null;
    _clearPairing();
  }

  void _clearPairing() {
    pairing = false;
    code = null;
    peerName = null;
    waiting = false;
  }

  Future<void> _loadPairables() async {
    if (!_browsing || !_session.hasHandle) return;
    pairables = await _session.handle.nearbyPairables();
    notifyListeners();
  }
}

/// `123456` as `123 456`, as both screens show it.
String formatPairingCode(int code) {
  final digits = code.toString().padLeft(6, '0');
  return '${digits.substring(0, 3)} ${digits.substring(3)}';
}
