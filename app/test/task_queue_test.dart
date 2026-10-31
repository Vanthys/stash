import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/task_queue.dart';

void main() {
  test('runs at most maxConcurrent jobs at once', () async {
    final queue = TaskQueue(2);
    final gates = List.generate(4, (_) => Completer<void>());
    var running = 0;
    var peak = 0;
    final results = [
      for (var i = 0; i < 4; i++)
        queue.run(() async {
          running++;
          peak = running > peak ? running : peak;
          await gates[i].future;
          running--;
          return i;
        }),
    ];
    await pumpEventQueue();
    expect(running, 2);
    for (final gate in gates) {
      gate.complete();
      await pumpEventQueue();
    }
    expect(await Future.wait(results), [0, 1, 2, 3]);
    expect(peak, 2);
  });

  test('a job cancelled before its turn never runs', () async {
    final queue = TaskQueue(1);
    final gate = Completer<void>();
    var ran = false;
    var cancelled = false;
    final first = queue.run(() => gate.future);
    final second = queue.run(
      () async => ran = true,
      cancelled: () => cancelled,
    );
    cancelled = true;
    gate.complete();
    await first;
    expect(await second, isNull);
    expect(ran, isFalse);
  });

  test('a failing job frees its slot', () async {
    final queue = TaskQueue(1);
    await expectLater(
      queue.run<void>(() async => throw StateError('boom')),
      throwsStateError,
    );
    expect(await queue.run(() async => 1), 1);
  });
}
