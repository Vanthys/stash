import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

bool get _isMac => defaultTargetPlatform == TargetPlatform.macOS;

/// Ctrl with [key], or Cmd on macOS.
SingleActivator commandKey(LogicalKeyboardKey key) =>
    SingleActivator(key, control: !_isMac, meta: _isMac);

/// [commandKey] as shown to the user.
String commandLabel(String key) => _isMac ? '⌘$key' : 'Ctrl+$key';

/// The keys that remove something. A Mac's delete key is a backspace.
Iterable<LogicalKeyboardKey> get deleteKeys => [
  LogicalKeyboardKey.delete,
  if (_isMac) LogicalKeyboardKey.backspace,
];

/// Runs the first of [shortcuts] that [event] triggers.
KeyEventResult runShortcut(
  Map<ShortcutActivator, VoidCallback> shortcuts,
  KeyEvent event,
) {
  for (final MapEntry(key: activator, value: run) in shortcuts.entries) {
    if (activator.accepts(event, HardwareKeyboard.instance)) {
      run();
      return KeyEventResult.handled;
    }
  }
  return KeyEventResult.ignored;
}
