import 'package:flutter/widgets.dart';

/// Shared durations and curves, so transitions feel alike across the app.
abstract final class Motion {
  static const short = Duration(milliseconds: 150);
  static const medium = Duration(milliseconds: 250);
  static const curve = Curves.easeOutCubic;
}

/// Fades [child] in when first built, if [enabled]. Otherwise shows it as is.
class FadeIn extends StatelessWidget {
  final bool enabled;
  final Widget child;

  const FadeIn({super.key, this.enabled = true, required this.child});

  @override
  Widget build(BuildContext context) {
    if (!enabled) return child;
    return TweenAnimationBuilder<double>(
      tween: Tween(begin: 0, end: 1),
      duration: Motion.medium,
      curve: Motion.curve,
      builder: (context, value, child) => Opacity(opacity: value, child: child),
      child: child,
    );
  }
}
