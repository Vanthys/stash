import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../icon/design.dart' show IconTint, iconPresets;
import '../icon/render.dart';
import '../services/theme_settings.dart';

/// The app icon as the launcher shows it: the system accent's, or the chosen
/// or matching preset's.
class AppLogo extends StatelessWidget {
  final double size;

  const AppLogo({super.key, required this.size});

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<ThemeSettings>();
    final color = settings.iconColor;
    final tint = color != null
        ? IconTint.of(color.toARGB32())
        : iconPresets.firstWhere((p) => p.$1 == settings.effectiveIcon.name).$2;
    return CustomPaint(size: Size.square(size), painter: AppIconPainter(tint));
  }
}
