import 'dart:math';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:video_player/video_player.dart';

import '../../core/theme.dart';
import '../../core/ui/corners.dart';
import '../../core/utils/audio_wave.dart';

/// Waveform bars, filled in [playedColor] up to [progress].
class WaveformBars extends StatelessWidget {
  const WaveformBars({
    super.key,
    required this.peaks,
    required this.color,
    this.playedColor,
    this.progress = 0,
  });

  final List<int> peaks;
  final Color color;
  final Color? playedColor;

  /// 0-1.
  final double progress;

  @override
  Widget build(BuildContext context) => CustomPaint(
    painter: _WavePainter(peaks, color, playedColor ?? color, progress),
    size: Size.infinite,
  );
}

class _WavePainter extends CustomPainter {
  _WavePainter(this.peaks, this.color, this.playedColor, this.progress);

  final List<int> peaks;
  final Color color;
  final Color playedColor;
  final double progress;

  @override
  void paint(Canvas canvas, Size size) {
    if (peaks.isEmpty || size.isEmpty) return;
    final slot = size.width / peaks.length;
    final barWidth = max(1.0, slot * 0.6);
    final played = Paint()..color = playedColor;
    final rest = Paint()..color = color;
    for (var i = 0; i < peaks.length; i++) {
      // Silence still shows as a dot, so the bar count reads as length.
      final height = max(barWidth, size.height * peaks[i] / 255);
      final left = i * slot + (slot - barWidth) / 2;
      final rect = RRect.fromRectAndRadius(
        Rect.fromLTWH(left, (size.height - height) / 2, barWidth, height),
        Radius.circular(barWidth / 2),
      );
      canvas.drawRRect(
        rect,
        (i + 0.5) / peaks.length <= progress ? played : rest,
      );
    }
  }

  @override
  bool shouldRepaint(_WavePainter old) =>
      old.peaks != peaks ||
      old.color != color ||
      old.playedColor != playedColor ||
      old.progress != progress;
}

/// An audio attachment on a card: its waveform, duration and name. [wave] is
/// null until it's measured, or when it can't be.
class AudioTile extends StatelessWidget {
  const AudioTile({
    super.key,
    required this.name,
    required this.wave,
    required this.loading,
  });

  final String name;
  final AudioWave? wave;
  final bool loading;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final peaks = wave?.peaks ?? const <int>[];
    final duration = wave?.duration;
    Widget waveArea() => peaks.isNotEmpty
        ? WaveformBars(peaks: peaks, color: scheme.primary)
        : Center(
            child: loading
                ? const SizedBox.square(
                    dimension: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : Icon(Icons.graphic_eq, color: scheme.onSurfaceVariant),
          );
    return LayoutBuilder(
      builder: (context, constraints) {
        // A list tile's leading square: only the waveform fits.
        final square = constraints.maxHeight < 80;
        final small = Theme.of(context).textTheme.labelSmall;
        return Container(
          decoration: BoxDecoration(
            color: square ? scheme.surfaceContainerHighest : scheme.inset,
            borderRadius: Corners.part,
          ),
          padding: const EdgeInsets.all(8),
          child: square
              ? waveArea()
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        const Icon(Icons.audiotrack_outlined, size: 20),
                        const Spacer(),
                        if (duration != null)
                          Text(formatDuration(duration), style: small),
                      ],
                    ),
                    const SizedBox(height: 4),
                    Expanded(child: waveArea()),
                    const SizedBox(height: 4),
                    Text(
                      name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontSize: 12),
                    ),
                  ],
                ),
        );
      },
    );
  }
}

/// Play, pause and seek an audio file. Seeks by tapping or dragging the
/// waveform, or a slider when there's none. Space plays and pauses.
class AudioPlayerView extends StatefulWidget {
  const AudioPlayerView({super.key, required this.controller, this.wave});

  final VideoPlayerController controller;
  final AudioWave? wave;

  @override
  State<AudioPlayerView> createState() => _AudioPlayerViewState();
}

class _AudioPlayerViewState extends State<AudioPlayerView> {
  /// Where a drag is, shown instead of the player's position until it ends,
  /// so the bar doesn't jump back while the seek catches up.
  double? _dragging;

  VideoPlayerController get _controller => widget.controller;

  void _toggle() {
    final value = _controller.value;
    if (value.isPlaying) {
      _controller.pause();
      return;
    }
    // Played to the end: start over.
    if (value.duration > Duration.zero && value.position >= value.duration) {
      _controller.seekTo(Duration.zero);
    }
    _controller.play();
  }

  void _seekTo(double fraction) {
    final duration = _controller.value.duration;
    _controller.seekTo(duration * fraction.clamp(0.0, 1.0));
  }

  double _fractionAt(double dx, double width) =>
      width <= 0 ? 0 : (dx / width).clamp(0.0, 1.0);

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final peaks = widget.wave?.peaks ?? const <int>[];
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.space): _toggle},
      child: Focus(
        autofocus: true,
        child: ValueListenableBuilder<VideoPlayerValue>(
          valueListenable: _controller,
          builder: (context, value, _) {
            final duration = value.duration;
            final played = duration > Duration.zero
                ? value.position.inMilliseconds / duration.inMilliseconds
                : 0.0;
            final progress = (_dragging ?? played).clamp(0.0, 1.0);
            final shown = _dragging == null
                ? value.position
                : duration * progress;
            return Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 560),
                child: Padding(
                  padding: const EdgeInsets.all(24),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (peaks.isNotEmpty)
                        SizedBox(
                          height: 96,
                          child: LayoutBuilder(
                            builder: (context, constraints) {
                              final width = constraints.maxWidth;
                              return GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onTapUp: (d) => _seekTo(
                                  _fractionAt(d.localPosition.dx, width),
                                ),
                                onHorizontalDragStart: (d) => setState(
                                  () => _dragging = _fractionAt(
                                    d.localPosition.dx,
                                    width,
                                  ),
                                ),
                                onHorizontalDragUpdate: (d) => setState(
                                  () => _dragging = _fractionAt(
                                    d.localPosition.dx,
                                    width,
                                  ),
                                ),
                                onHorizontalDragEnd: (_) {
                                  final to = _dragging;
                                  setState(() => _dragging = null);
                                  if (to != null) _seekTo(to);
                                },
                                child: WaveformBars(
                                  peaks: peaks,
                                  color: scheme.outlineVariant,
                                  playedColor: scheme.primary,
                                  progress: progress,
                                ),
                              );
                            },
                          ),
                        )
                      else
                        Slider(
                          value: progress,
                          onChanged: duration > Duration.zero
                              ? (v) => setState(() => _dragging = v)
                              : null,
                          onChangeEnd: (v) {
                            setState(() => _dragging = null);
                            _seekTo(v);
                          },
                        ),
                      const SizedBox(height: 8),
                      Row(
                        children: [
                          Text(formatDuration(shown)),
                          const Spacer(),
                          Text(formatDuration(duration)),
                        ],
                      ),
                      const SizedBox(height: 16),
                      IconButton.filled(
                        tooltip: value.isPlaying ? 'Pause' : 'Play',
                        iconSize: 40,
                        onPressed: _toggle,
                        icon: Icon(
                          value.isPlaying ? Icons.pause : Icons.play_arrow,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            );
          },
        ),
      ),
    );
  }
}
