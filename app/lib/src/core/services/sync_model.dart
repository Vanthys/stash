import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart'
    show AppLifecycleState, WidgetsBinding, WidgetsBindingObserver;
import 'package:shared_preferences/shared_preferences.dart';

import '../ui/platform.dart';
import 'app_log.dart';
import 'multicast_lock.dart';
import 'stash_service.dart';

/// Sync status, manual sync, the background relay loop and LAN sync.
class SyncModel extends ChangeNotifier with WidgetsBindingObserver {
  SyncModel(this._session);

  final StashService _session;

  static const _backgroundSyncKey = 'stash.background_sync_enabled';
  static const _lanSyncKey = 'stash.lan_sync_enabled';
  static const _uploadLimitKey = 'stash.upload_limit_bytes';

  /// Attachments up to this size go to the relay right away.
  static const defaultUploadLimit = 20 * 1024 * 1024;

  /// What [uploadLimit] is stored as when there is none.
  static const _noUploadLimit = 0;

  SyncSummaryView? lastSyncSummary;
  SyncPathView? lastSyncPath;
  DateTime? lastSyncAt;
  bool backgroundSyncOn = false;

  /// Syncing with devices on the same network. On by default.
  bool lanSyncOn = false;
  bool syncing = false;

  /// Larger attachments are uploaded to the relay only when another device
  /// asks for them. Null uploads everything the relay accepts.
  int? uploadLimit = defaultUploadLimit;

  /// Cleared by the next successful poll.
  String? syncError;

  /// The relay refused this device's passphrase. Cleared by the next
  /// successful poll or a new relay setting.
  bool relayPassphraseRejected = false;

  /// Mobile OSes cut network access for backgrounded apps, so polling then
  /// only produces errors. The loop stops while paused and restarts on resume,
  /// polling once right away.
  bool _pausedInBackground = false;

  /// The last lifecycle state was paused. Unlike [_pausedInBackground], also
  /// set when there was nothing to pause yet.
  bool _inBackground = false;

  /// The network can take a moment to come back after the phone unlocks, so
  /// polls failing right after a resume aren't shown.
  static const _resumeGrace = Duration(seconds: 20);
  DateTime? _quietUntil;

  /// Pauses and resumes run one at a time, in order: a quick round trip to
  /// the background could otherwise stop LAN sync after it restarted.
  Future<void> _lifecycle = Future.value();

  void observeAppLifecycle() => WidgetsBinding.instance.addObserver(this);

  Future<void> attach() async {
    final prefs = await SharedPreferences.getInstance();
    final storedLimit = prefs.getInt(_uploadLimitKey) ?? defaultUploadLimit;
    uploadLimit = storedLimit == _noUploadLimit ? null : storedLimit;
    await _session.handle.setUploadLimit(bytes: uploadLimit);
    if (prefs.getBool(_backgroundSyncKey) ?? false) {
      try {
        await _session.handle.syncStart();
        backgroundSyncOn = true;
      } on ApiError catch (e) {
        AppLog.instance.warning(
          'background sync failed to start: ${e.message}',
        );
      }
    }
    if (prefs.getBool(_lanSyncKey) ?? true) {
      lanSyncOn = await _startLan();
    }
    notifyListeners();
    // Paused while attaching, before there was anything to stop.
    if (_inBackground) _inOrder(_pause);
  }

  Future<bool> _startLan() async {
    try {
      await MulticastLock.acquire();
      await _session.handle.lanStart();
      return true;
    } catch (e) {
      AppLog.instance.warning(
        'LAN sync failed to start: ${e is ApiError ? e.message : e}',
      );
      await MulticastLock.release();
      return false;
    }
  }

  Future<void> _stopLan() async {
    await _session.handle.lanStop();
    await MulticastLock.release();
  }

  /// Screens update once the next attach loads new data.
  void detach() {
    lastSyncSummary = null;
    lastSyncPath = null;
    lastSyncAt = null;
    backgroundSyncOn = false;
    if (lanSyncOn) unawaited(MulticastLock.release());
    lanSyncOn = false;
    _pausedInBackground = false;
    _quietUntil = null;
    syncing = false;
    syncError = null;
    relayPassphraseRejected = false;
  }

  Future<void> clearStored() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_backgroundSyncKey);
    await prefs.remove(_lanSyncKey);
  }

  /// For a new stash, before it attaches: nothing carries over from the last.
  Future<void> startFresh({
    required bool lanSync,
    required bool backgroundSync,
  }) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_lanSyncKey, lanSync);
    await prefs.setBool(_backgroundSyncKey, backgroundSync);
  }

  void onError(String message) {
    // From a poll that was still running when the app was paused, or one
    // that ran before the network came back.
    if (_pausedInBackground) return;
    final quietUntil = _quietUntil;
    if (quietUntil != null && DateTime.now().isBefore(quietUntil)) return;
    // Repeats on every poll. Only rebuild on change.
    if (message == syncError) return;
    syncError = message;
    AppLog.instance.warning('sync error: $message');
    notifyListeners();
  }

  /// Not a network hiccup, so shown even right after a resume.
  void onPassphraseRejected() {
    if (relayPassphraseRejected) return;
    relayPassphraseRejected = true;
    syncError = null;
    AppLog.instance.warning('the relay rejected the passphrase');
    notifyListeners();
  }

  void onRelayChanged() {
    if (!relayPassphraseRejected) return;
    relayPassphraseRejected = false;
    notifyListeners();
  }

  void onCompleted(SyncPathView path, SyncSummaryView summary) {
    syncError = null;
    relayPassphraseRejected = false;
    lastSyncPath = path;
    lastSyncSummary = summary;
    lastSyncAt = DateTime.now();
    notifyListeners();
  }

  Future<SyncSummaryView> syncNow() async {
    syncing = true;
    notifyListeners();
    try {
      final summary = await _session.handle.syncNow();
      lastSyncSummary = summary;
      lastSyncAt = DateTime.now();
      return summary;
    } finally {
      syncing = false;
      notifyListeners();
    }
  }

  Future<void> setBackgroundSync(bool on) async {
    if (on) {
      await _session.handle.syncStart();
    } else {
      await _session.handle.syncStop();
    }
    backgroundSyncOn = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_backgroundSyncKey, on);
  }

  Future<void> setLanSync(bool on) async {
    if (on) {
      if (!await _startLan()) throw StateError('LAN sync failed to start');
    } else {
      await _stopLan();
    }
    lanSyncOn = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_lanSyncKey, on);
  }

  Future<void> setUploadLimit(int? bytes) async {
    await _session.handle.setUploadLimit(bytes: bytes);
    uploadLimit = bytes;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setInt(_uploadLimitKey, bytes ?? _noUploadLimit);
  }

  /// For newly joined devices. Also retries failed blob uploads.
  Future<int> resyncAll() async => _session.handle.resyncAll();

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!hostIsMobile) return;
    switch (state) {
      case AppLifecycleState.paused:
        _inBackground = true;
        _inOrder(_pause);
      case AppLifecycleState.resumed:
        _inBackground = false;
        _inOrder(_resume);
      default:
        break;
    }
  }

  /// A failed step doesn't stop the ones after it.
  void _inOrder(Future<void> Function() step) {
    _lifecycle = _lifecycle.then((_) => step()).catchError((Object e) {
      AppLog.instance.warning('sync lifecycle: $e');
    });
  }

  /// The other devices aren't told: this one still reads the relay on resume.
  Future<void> _pause() async {
    if (!_session.hasHandle || _pausedInBackground) return;
    if (!backgroundSyncOn && !lanSyncOn) return;
    _pausedInBackground = true;
    try {
      await _session.handle.syncPause();
      if (lanSyncOn) await MulticastLock.release();
    } catch (e) {
      debugPrint('SyncModel._pause: $e');
    }
  }

  Future<void> _resume() async {
    if (!_pausedInBackground) return;
    _pausedInBackground = false;
    _quietUntil = DateTime.now().add(_resumeGrace);
    syncError = null;
    notifyListeners();
    if (!_session.hasHandle) return;
    if (lanSyncOn) await MulticastLock.acquire();
    try {
      await _session.handle.syncResume();
    } on ApiError catch (e) {
      // Only LAN sync can fail to restart.
      AppLog.instance.warning('LAN sync failed to restart: ${e.message}');
      await MulticastLock.release();
      lanSyncOn = false;
      notifyListeners();
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
