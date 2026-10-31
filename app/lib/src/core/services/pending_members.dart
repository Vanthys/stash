import 'dart:convert';

import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';

/// Accepted devices not heard from yet, as base64 ids. A join that never
/// completes would otherwise look like a working one.
class PendingMembers {
  static const _prefsKey = 'stash.pending_members';
  static const _requestsKey = 'stash.pending_member_requests';

  /// Null until loaded from prefs.
  Set<String>? _ids;

  /// Each device's pairing request code, to accept it again and show a fresh
  /// response. Public: it holds only the device's signed join.
  Map<String, String> _requests = {};

  bool get isEmpty => _ids?.isEmpty ?? true;

  bool contains(String deviceId) => _ids?.contains(deviceId) ?? false;

  String? requestFor(String deviceId) => _requests[deviceId];

  Future<void> add(String deviceId, {String? requestCode}) async {
    (await _load()).add(deviceId);
    if (requestCode != null) _requests[deviceId] = requestCode;
    await _save();
  }

  /// Drops devices that are gone or have been heard from.
  Future<void> reconcile(
    List<DeviceView> members,
    Future<bool> Function(String deviceId) heardFrom,
  ) async {
    final pending = await _load();
    if (pending.isEmpty) return;
    final before = pending.length;
    final present = {for (final m in members) m.deviceId};
    for (final id in pending.toList()) {
      if (!present.contains(id) || await heardFrom(id)) pending.remove(id);
    }
    final requestsBefore = _requests.length;
    _requests.removeWhere((id, _) => !pending.contains(id));
    if (pending.length != before || _requests.length != requestsBefore) {
      await _save();
    }
  }

  /// Reloaded from prefs on next use.
  void unload() {
    _ids = null;
    _requests = {};
  }

  Future<void> clearStored() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_prefsKey);
    await prefs.remove(_requestsKey);
    unload();
  }

  Future<Set<String>> _load() async {
    final cached = _ids;
    if (cached != null) return cached;
    final prefs = await SharedPreferences.getInstance();
    _requests = _decodeRequests(prefs.getString(_requestsKey));
    return _ids = (prefs.getStringList(_prefsKey) ?? const []).toSet();
  }

  /// Corrupt prefs only cost the "show code again" option, never startup.
  static Map<String, String> _decodeRequests(String? stored) {
    if (stored == null) return {};
    try {
      final decoded = jsonDecode(stored);
      if (decoded is Map) return Map<String, String>.from(decoded);
    } catch (_) {}
    return {};
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setStringList(_prefsKey, (_ids ?? {}).toList());
    await prefs.setString(_requestsKey, jsonEncode(_requests));
  }
}
