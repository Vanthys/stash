import 'dart:async';
import 'dart:collection';

/// Runs at most [maxConcurrent] jobs at once, the rest in order of arrival.
class TaskQueue {
  TaskQueue(this.maxConcurrent);

  final int maxConcurrent;
  final Queue<_Job<Object?>> _waiting = Queue();
  int _running = 0;

  /// Null if [cancelled] is true by the time the job's turn comes, in which
  /// case it never runs.
  Future<T?> run<T>(Future<T> Function() job, {bool Function()? cancelled}) {
    final entry = _Job<T>(job, cancelled ?? () => false);
    _waiting.add(entry);
    _pump();
    return entry.completer.future;
  }

  void _pump() {
    while (_running < maxConcurrent && _waiting.isNotEmpty) {
      final entry = _waiting.removeFirst();
      if (entry.cancelled()) {
        entry.completer.complete(null);
        continue;
      }
      _running++;
      unawaited(
        entry.start().whenComplete(() {
          _running--;
          _pump();
        }),
      );
    }
  }
}

class _Job<T> {
  _Job(this.body, this.cancelled);

  final Future<T> Function() body;
  final bool Function() cancelled;
  final Completer<T?> completer = Completer();

  Future<void> start() async {
    try {
      completer.complete(await body());
    } catch (e, stack) {
      completer.completeError(e, stack);
    }
  }
}
