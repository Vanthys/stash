// In-memory only: entries can mention relay hosts, so the user decides what
// leaves the device. Rust's log comes in through StashService.
import 'dart:collection';

import 'package:flutter/foundation.dart';

enum LogLevel { info, warning, error }

class LogEntry {
  final DateTime time;
  final LogLevel level;
  final String message;

  const LogEntry(this.time, this.level, this.message);

  String get formatted {
    final t = time;
    String two(int n) => n.toString().padLeft(2, '0');
    final stamp =
        '${two(t.hour)}:${two(t.minute)}:${two(t.second)}.${t.millisecond.toString().padLeft(3, '0')}';
    return '$stamp ${level.name[0].toUpperCase()}  $message';
  }
}

class AppLog extends ChangeNotifier {
  AppLog._();
  static final AppLog instance = AppLog._();

  static const _capacity = 1000;
  final Queue<LogEntry> _entries = Queue();

  /// Oldest first.
  List<LogEntry> get entries => List.unmodifiable(_entries);

  void add(LogLevel level, String message) {
    _entries.addLast(LogEntry(DateTime.now(), level, message));
    while (_entries.length > _capacity) {
      _entries.removeFirst();
    }
    notifyListeners();
  }

  void info(String message) => add(LogLevel.info, message);
  void warning(String message) => add(LogLevel.warning, message);
  void error(String message) => add(LogLevel.error, message);

  void clear() {
    _entries.clear();
    notifyListeners();
  }

  /// Newest first.
  String get text =>
      _entries.toList().reversed.map((e) => e.formatted).join('\n');

  /// Captures `debugPrint` and uncaught errors, still forwarding to the original handlers.
  static void install() {
    final originalPrint = debugPrint;
    debugPrint = (String? message, {int? wrapWidth}) {
      if (message != null) instance.info(message);
      originalPrint(message, wrapWidth: wrapWidth);
    };
    final originalOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      instance.error(
        '${details.exceptionAsString()}\n${details.stack ?? ''}'.trimRight(),
      );
      originalOnError?.call(details);
    };
    final originalPlatformError = PlatformDispatcher.instance.onError;
    PlatformDispatcher.instance.onError = (error, stack) {
      instance.error('$error\n$stack'.trimRight());
      return originalPlatformError?.call(error, stack) ?? false;
    };
  }
}
