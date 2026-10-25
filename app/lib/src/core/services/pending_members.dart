import 'dart:typed_data';

import 'package:shared_preferences/shared_preferences.dart';

import '../../rust_api.dart';
import '../utils/item_ids.dart';

/// Accepted devices not heard from yet, as base64 ids. A join that never
/// completes would otherwise look like a working one.
class PendingMembers {
  static const _prefsKey = 'stash.pending_members';

  /// Null until loaded from prefs.
  Set<String>? _ids;

  bool get isEmpty => _ids?.isEmpty ?? true;

  bool contains(Uint8List deviceId) => _ids?.contains(idKey(deviceId)) ?? false;

  Future<void> add(Uint8List deviceId) async {
    (await _load()).add(idKey(deviceId));
    await _save();
  }

  /// Drops devices that are gone or have been heard from.
  Future<void> reconcile(
    List<DeviceView> members,
    Future<bool> Function(Uint8List deviceId) heardFrom,
  ) async {
    final pending = await _load();
    if (pending.isEmpty) return;
    final before = pending.length;
    final present = {for (final m in members) idKey(m.deviceId): m.deviceId};
    for (final key in pending.toList()) {
      final id = present[key];
      if (id == null || await heardFrom(id)) pending.remove(key);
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
