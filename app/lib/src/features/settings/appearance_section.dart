import 'package:dynamic_color/dynamic_color.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/theme_settings.dart';
import '../../core/services/window_chrome.dart';

class AppearanceBody extends StatelessWidget {
  const AppearanceBody({super.key});

  @override
  Widget build(BuildContext context) {
    final settings = context.watch<ThemeSettings>();
    final label = Theme.of(context).textTheme.labelLarge;
    return DynamicColorBuilder(
      builder: (lightDynamic, _) {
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
                selected: {
                  settings.amoled ? ThemeMode.dark : settings.themeMode,
                },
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
      },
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
