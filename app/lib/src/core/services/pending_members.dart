import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';

/// Accepted devices not heard from yet, as base64 ids. A join that never
/// completes would otherwise look like a working one.
class PendingMembers {
  static const _prefsKey = 'stash.pending_members';

  /// Null until loaded from prefs.
  Set<String>? _ids;

  bool get isEmpty => _ids?.isEmpty ?? true;

  bool contains(String deviceId) => _ids?.contains(deviceId) ?? false;

  Future<void> add(String deviceId) async {
    (await _load()).add(deviceId);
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
    if (pending.length != before) await _save();
  }

  /// Reloaded from prefs on next use.
  void unload() => _ids = null;

  Future<void> clearStored() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(_prefsKey);
    _ids = null;
  }

  Future<Set<String>> _load() async {
    final cached = _ids;
    if (cached != null) return cached;
    final prefs = await SharedPreferences.getInstance();
    return _ids = (prefs.getStringList(_prefsKey) ?? const []).toSet();
  }

  Future<void> _save() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setStringList(_prefsKey, (_ids ?? {}).toList());
  }
}
