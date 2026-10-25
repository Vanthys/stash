import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart'
    show AppLifecycleState, WidgetsBinding, WidgetsBindingObserver;
import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import 'app_log.dart';
import 'stash_service.dart';

/// Sync status, manual sync and the background sync loop.
class SyncModel extends ChangeNotifier with WidgetsBindingObserver {
  SyncModel(this._session);

  final StashService _session;

  static const _backgroundSyncKey = 'stash.background_sync_enabled';

  SyncSummaryView? lastSyncSummary;
  SyncPathView? lastSyncPath;
  DateTime? lastSyncAt;
  bool backgroundSyncOn = false;
  bool syncing = false;

  /// Cleared by the next successful poll.
  String? syncError;

  /// Mobile OSes cut network access for backgrounded apps, so polling then
  /// only produces errors. The loop stops while paused and restarts on resume,
  /// polling once right away.
  bool _pausedInBackground = false;

  void observeAppLifecycle() => WidgetsBinding.instance.addObserver(this);

  Future<void> attach() async {
    final prefs = await SharedPreferences.getInstance();
    if (prefs.getBool(_backgroundSyncKey) ?? false) {
      try {
        await _session.handle.syncStart(directListenAddr: null);
        backgroundSyncOn = true;
      } on ApiError catch (e) {
        AppLog.instance.warning(
          'background sync failed to start: ${e.message}',
        );
      }
    }
    notifyListeners();
  }

  /// Screens update once the next attach loads new data.
  void detach() {
    lastSyncSummary = null;
    lastSyncPath = null;
    lastSyncAt = null;
    backgroundSyncOn = false;
    _pausedInBackground = false;
    syncing = false;
    syncError = null;
  }

  Future<void> clearStored() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_backgroundSyncKey);
  }

  void onError(String message) {
    // From a poll that was still running when the app was paused.
    if (_pausedInBackground) return;
    // Repeats on every poll. Only rebuild on change.
    if (message == syncError) return;
    syncError = message;
    AppLog.instance.warning('sync error: $message');
    notifyListeners();
  }

  void onCompleted(SyncPathView path, SyncSummaryView summary) {
    syncError = null;
    lastSyncPath = path;
    lastSyncSummary = summary;
    lastSyncAt = DateTime.now();
    notifyListeners();
    // Items pulled from peers get no ItemUpsert of their own.
    if (summary.applied > BigInt.zero) unawaited(_session.refreshAll());
  }

  Future<SyncSummaryView> syncNow() async {
    syncing = true;
    notifyListeners();
    try {
      final summary = await _session.handle.syncNow();
      lastSyncSummary = summary;
      lastSyncAt = DateTime.now();
      if (summary.applied > BigInt.zero) await _session.refreshAll();
      return summary;
    } finally {
      syncing = false;
      notifyListeners();
    }
  }

  Future<void> setBackgroundSync(bool on) async {
    if (on) {
      await _session.handle.syncStart(directListenAddr: null);
    } else {
      await _session.handle.syncStop();
    }
    backgroundSyncOn = on;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_backgroundSyncKey, on);
  }

  /// For newly joined devices. Also retries failed blob uploads.
  Future<int> resyncAll() async => (await _session.handle.resyncAll()).toInt();

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (kIsWeb || !(Platform.isAndroid || Platform.isIOS)) return;
    switch (state) {
      case AppLifecycleState.paused:
        unawaited(_pause());
      case AppLifecycleState.resumed:
        unawaited(_resume());
      default:
        break;
    }
  }

  Future<void> _pause() async {
    if (!_session.hasHandle || !backgroundSyncOn || _pausedInBackground) return;
    _pausedInBackground = true;
    try {
      await _session.handle.syncStop();
    } catch (e) {
      debugPrint('SyncModel._pause: $e');
    }
  }

  Future<void> _resume() async {
    if (!_pausedInBackground) return;
    _pausedInBackground = false;
    syncError = null;
    notifyListeners();
    if (!_session.hasHandle || !backgroundSyncOn) return;
    try {
      await _session.handle.syncStart(directListenAddr: null);
    } on ApiError catch (e) {
      AppLog.instance.warning(
        'background sync failed to restart: ${e.message}',
      );
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
