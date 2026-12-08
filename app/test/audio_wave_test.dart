import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:stash/src/core/utils/audio_wave.dart';
import 'package:stash/src/features/home/audio_wave_view.dart';

void main() {
  test('a wave survives the cache', () {
    final wave = AudioWave(
      duration: const Duration(minutes: 3, seconds: 7),
      peaks: Uint8List.fromList([0, 128, 255]),
    );
    final back = AudioWave.decode(wave.encode())!;
    expect(back.duration, wave.duration);
    expect(back.peaks, [0, 128, 255]);
  });

  test('an unknown duration and no bars, as for Opus', () {
    final back = AudioWave.decode(
      AudioWave(duration: null, peaks: Uint8List(0)).encode(),
    )!;
    expect(back.duration, isNull);
    expect(back.peaks, isEmpty);
  });

  test('other bytes are not a wave', () {
    expect(AudioWave.decode(Uint8List.fromList([0x89, 0x50, 0x4e])), isNull);
    expect(AudioWave.decode(Uint8List.fromList([9, 0, 0, 0, 0])), isNull);
  });

  test('durations read like a player', () {
    expect(formatDuration(Duration.zero), '0:00');
    expect(formatDuration(const Duration(seconds: 65)), '1:05');
    expect(
      formatDuration(const Duration(hours: 1, minutes: 2, seconds: 3)),
      '1:02:03',
    );
  });

  Widget tile(AudioWave? wave, {double size = 160, bool loading = false}) =>
      MaterialApp(
        home: Center(
          child: SizedBox.square(
            dimension: size,
            child: AudioTile(name: 'memo.m4a', wave: wave, loading: loading),
          ),
        ),
      );

  testWidgets('the card shows the waveform, duration and name', (tester) async {
    await tester.pumpWidget(
      tile(
        AudioWave(
          duration: const Duration(seconds: 42),
          peaks: Uint8List.fromList([10, 200, 255, 30]),
        ),
      ),
    );
    expect(find.text('0:42'), findsOneWidget);
    expect(find.text('memo.m4a'), findsOneWidget);
    expect(find.byType(WaveformBars), findsOneWidget);
  });

  testWidgets('without bars it falls back to an icon', (tester) async {
    await tester.pumpWidget(
      tile(AudioWave(duration: null, peaks: Uint8List(0))),
    );
    expect(find.byType(WaveformBars), findsNothing);
    expect(find.byIcon(Icons.graphic_eq), findsOneWidget);
  });

  testWidgets('a list tile square only fits the waveform', (tester) async {
    await tester.pumpWidget(
      tile(
        AudioWave(
          duration: const Duration(seconds: 5),
          peaks: Uint8List.fromList([255]),
        ),
        size: 48,
      ),
    );
    expect(find.text('memo.m4a'), findsNothing);
    expect(find.byType(WaveformBars), findsOneWidget);
  });
}
