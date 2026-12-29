/// Lets a page hold up leaving what it's shown in, such as to ask about
/// unsaved changes.
class LeaveGuard {
  Future<bool> Function()? _ask;

  void hold(Future<bool> Function() ask) => _ask = ask;

  void release(Future<bool> Function() ask) {
    if (_ask == ask) _ask = null;
  }

  Future<bool> mayLeave() async => await _ask?.call() ?? true;
}
