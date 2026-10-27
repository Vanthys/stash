import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/icon/design.dart' show IconTint;
import '../../core/icon/render.dart';
import '../../core/services/app_icon.dart';
import '../../core/services/theme_settings.dart';
import '../../core/services/window_chrome.dart';

class AppearanceBody extends StatelessWidget {
  const AppearanceBody({super.key});

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<ThemeSettings>();
    final label = Theme.of(context).textTheme.labelLarge;
    final lightDynamic = settings.system.light;
    final systemAvailable = lightDynamic != null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
          child: Text('Theme', style: label),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: SegmentedButton<ThemeMode>(
            segments: const [
              ButtonSegment(
                value: ThemeMode.system,
                label: Text('System'),
                icon: Icon(Icons.brightness_auto),
              ),
              ButtonSegment(
                value: ThemeMode.light,
                label: Text('Light'),
                icon: Icon(Icons.light_mode),
              ),
              ButtonSegment(
                value: ThemeMode.dark,
                label: Text('Dark'),
                icon: Icon(Icons.dark_mode),
              ),
            ],
            selected: {settings.amoled ? ThemeMode.dark : settings.themeMode},
            onSelectionChanged: settings.amoled
                ? null
                : (selection) => settings.setThemeMode(selection.first),
          ),
        ),
        SwitchListTile(
          title: const Text('Pure black'),
          subtitle: const Text(
            'True black background for OLED screens. Always uses the dark theme.',
          ),
          value: settings.amoled,
          onChanged: settings.setAmoled,
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 16, 16, 12),
          child: Text('Accent color', style: label),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Wrap(
            spacing: 12,
            runSpacing: 12,
            children: [
              if (systemAvailable)
                _Swatch(
                  tooltip: 'System colors',
                  color: lightDynamic.primary,
                  icon: Icons.auto_awesome,
                  selected: settings.useSystemColors,
                  onTap: () => settings.setUseSystemColors(true),
                ),
              for (final accent in AccentColor.values)
                _Swatch(
                  tooltip: accent.label,
                  color: accent.seed,
                  selected:
                      !(systemAvailable && settings.useSystemColors) &&
                      accent == settings.accent,
                  onTap: () => settings.setAccent(accent),
                ),
            ],
          ),
        ),
        if (AppIcon.supported) const _IconPicker(),
        if (WindowChrome.platformHasChrome) ...[
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 24, 16, 0),
            child: Text('Window', style: label),
          ),
          const _TitleBarSwitch(),
        ],
        const SizedBox(height: 16),
      ],
    );
  }
}

/// The launcher, taskbar or dock icon: follows the accent, or a fixed one.
class _IconPicker extends StatelessWidget {
  const _IconPicker();

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<ThemeSettings>();
    final theme = Theme.of(context);
    final note = AppIcon.delayNote;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 24, 16, 12),
          child: Text('App icon', style: theme.textTheme.labelLarge),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              _IconTile(
                tooltip: settings.systemColorsActive
                    ? 'Match system colors'
                    : 'Match accent',
                // What choosing it would show, even while a fixed icon is.
                icon: settings.systemColorsActive
                    ? _iconImage(
                        AppIcon.supportsColor ? settings.system.accent : null,
                        AccentColor.closestTo(settings.system.accent!),
                      )
                    : _iconImage(null, settings.accent),
                badge: Icons.palette_outlined,
                selected: settings.icon == null,
                onTap: () => settings.setIcon(null),
              ),
              for (final accent in AccentColor.values)
                _IconTile(
                  tooltip: accent.label,
                  icon: _iconImage(null, accent),
                  selected: settings.icon == accent,
                  onTap: () => settings.setIcon(accent),
                ),
            ],
          ),
        ),
        if (note != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
            child: Text(
              note,
              style: theme.textTheme.bodySmall?.copyWith(
                color: theme.colorScheme.onSurfaceVariant,
              ),
            ),
          ),
      ],
    );
  }
}

/// The icon drawn in [color], or else the pre-made one for [accent].
Widget _iconImage(Color? color, AccentColor accent) => color != null
    ? CustomPaint(
        size: const Size.square(36),
        painter: AppIconPainter(IconTint.of(color.toARGB32())),
      )
    : Image.asset(accent.iconAsset, width: 36, height: 36);

class _IconTile extends StatelessWidget {
  final String tooltip;
  final Widget icon;
  final IconData? badge;
  final bool selected;
  final VoidCallback onTap;

  const _IconTile({
    required this.tooltip,
    required this.icon,
    this.badge,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final shape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(12),
      side: selected
          ? BorderSide(color: scheme.onSurface, width: 2)
          : BorderSide(color: scheme.outlineVariant),
    );
    return Tooltip(
      message: tooltip,
      child: Material(
        shape: shape,
        color: selected ? scheme.secondaryContainer : Colors.transparent,
        child: InkWell(
          customBorder: shape,
          onTap: onTap,
          child: SizedBox(
            width: 52,
            height: 52,
            child: Stack(
              alignment: Alignment.center,
              children: [
                icon,
                if (badge != null)
                  Positioned(
                    right: 3,
                    bottom: 3,
                    child: Icon(badge, size: 14, color: scheme.onSurface),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _TitleBarSwitch extends StatelessWidget {
  const _TitleBarSwitch();

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>();
    return SwitchListTile(
      title: const Text('App title bar'),
      subtitle: Text(
        chrome.supported
            ? 'Off uses the system title bar.'
            : 'Not available on this system.',
      ),
      value: chrome.supported && chrome.enabled,
      onChanged: chrome.supported ? chrome.setEnabled : null,
    );
  }
}

class _Swatch extends StatelessWidget {
  final String tooltip;
  final Color color;
  final IconData? icon;
  final bool selected;
  final VoidCallback onTap;

  const _Swatch({
    required this.tooltip,
    required this.color,
    this.icon,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final onColor =
        ThemeData.estimateBrightnessForColor(color) == Brightness.dark
        ? Colors.white
        : Colors.black;
    return Tooltip(
      message: tooltip,
      child: InkWell(
        customBorder: const CircleBorder(),
        onTap: onTap,
        child: Container(
          width: 40,
          height: 40,
          decoration: BoxDecoration(
            color: color,
            shape: BoxShape.circle,
            border: selected
                ? Border.all(
                    color: Theme.of(context).colorScheme.onSurface,
                    width: 2,
                  )
                : null,
          ),
          child: selected
              ? Icon(Icons.check, color: onColor, size: 20)
              : (icon == null ? null : Icon(icon, color: onColor, size: 20)),
        ),
      ),
    );
  }
}
