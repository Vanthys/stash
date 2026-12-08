import 'package:material_ui/material_ui.dart';

import '../../core/utils/relative_time.dart';

/// Marks an item that expires. Sits on top of cards, so it has its own backdrop
class BurnBadge extends StatelessWidget {
  final int expiresAtMs;

  const BurnBadge({super.key, required this.expiresAtMs});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Tooltip(
      message:
          'Disappears ${formatAbsolute(DateTime.fromMillisecondsSinceEpoch(expiresAtMs.toInt()))}',
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: scheme.surface.withValues(alpha: 0.7),
          shape: BoxShape.circle,
        ),
        child: Padding(
          padding: const EdgeInsets.all(3),
          child: Icon(
            Icons.local_fire_department_outlined,
            size: 16,
            color: scheme.tertiary,
          ),
        ),
      ),
    );
  }
}
