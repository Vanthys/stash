import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../motion.dart';
import '../services/window_chrome.dart';

/// Puts the app title bar and resize handles around [child] while
/// [WindowChrome.isActive]. Goes in `MaterialApp.builder`, so it spans every route.
class WindowFrame extends StatelessWidget {
  final Widget child;

  const WindowFrame({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>();
    if (!chrome.isActive) return child;
    final edges = chrome.maximized ? const <ResizeEdge>{} : chrome.resizeEdges;
    return Stack(
      children: [
        Column(
          children: [
            const TitleBar(),
            Expanded(child: child),
          ],
        ),
        // Sides leave room for corner handles only when there are any.
        for (final edge in edges) _ResizeHandle(edge: edge, inset: edges.contains(ResizeEdge.topLeft) ? 12 : 0),
      ],
    );
  }
}

class TitleBar extends StatelessWidget {
  const TitleBar({super.key});

  bool get _gtkStyle => defaultTargetPlatform == TargetPlatform.linux;

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>();
    final scheme = Theme.of(context).colorScheme;
    final layout = chrome.buttonLayout;
    final foreground = chrome.focused ? scheme.onSurface : scheme.onSurface.withValues(alpha: 0.5);
    final title = Text(
      'Stash',
      style: Theme.of(context).textTheme.labelLarge?.copyWith(color: foreground),
      overflow: TextOverflow.ellipsis,
    );

    Widget buttons(List<WindowButton> side) => Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final button in side)
          _gtkStyle
              ? _GtkButton(button: button, maximized: chrome.maximized, color: foreground)
              : _WindowsButton(button: button, maximized: chrome.maximized, color: foreground),
      ],
    );

    return Material(
      color: scheme.surface,
      child: SizedBox(
        height: _gtkStyle ? 40 : 32,
        child: Row(
          children: [
            buttons(layout.start),
            Expanded(
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                // On pan, not pointer down: a press with no movement stays a
                // (double) tap for Flutter instead of entering the native move loop.
                onPanStart: (_) => chrome.startDrag(),
                onDoubleTap: chrome.toggleMaximize,
                onSecondaryTap: chrome.showWindowMenu,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 12),
                  child: _gtkStyle ? Center(child: title) : Align(alignment: Alignment.centerLeft, child: title),
                ),
              ),
            ),
            buttons(layout.end),
          ],
        ),
      ),
    );
  }
}

IconData _icon(WindowButton button, bool maximized) => switch (button) {
  WindowButton.minimize => Icons.minimize,
  WindowButton.maximize => maximized ? Icons.filter_none : Icons.crop_square,
  WindowButton.close => Icons.close,
};

String _tooltip(WindowButton button, bool maximized) => switch (button) {
  WindowButton.minimize => 'Minimize',
  WindowButton.maximize => maximized ? 'Restore' : 'Maximize',
  WindowButton.close => 'Close',
};

void _press(BuildContext context, WindowButton button) {
  final chrome = context.read<WindowChrome>();
  switch (button) {
    case WindowButton.minimize:
      chrome.minimize();
    case WindowButton.maximize:
      chrome.toggleMaximize();
    case WindowButton.close:
      chrome.close();
  }
}

/// Hover and press state for the window buttons, which can't use ink: the
/// title bar sits above the navigator's overlay.
class _HoverPress extends StatefulWidget {
  final String label;
  final VoidCallback onTap;
  final Widget Function(bool hovered, bool pressed) builder;

  const _HoverPress({required this.label, required this.onTap, required this.builder});

  @override
  State<_HoverPress> createState() => _HoverPressState();
}

class _HoverPressState extends State<_HoverPress> {
  bool _hovered = false;
  bool _pressed = false;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      label: widget.label,
      child: MouseRegion(
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() => _hovered = _pressed = false),
        child: GestureDetector(
          onTapDown: (_) => setState(() => _pressed = true),
          onTapCancel: () => setState(() => _pressed = false),
          onTapUp: (_) => setState(() => _pressed = false),
          onTap: widget.onTap,
          child: widget.builder(_hovered, _pressed),
        ),
      ),
    );
  }
}

/// Wide rectangular buttons flush with the top edge, as on Windows 11.
class _WindowsButton extends StatelessWidget {
  final WindowButton button;
  final bool maximized;
  final Color color;

  const _WindowsButton({required this.button, required this.maximized, required this.color});

  static const _closeRed = Color(0xFFC42B1C);

  @override
  Widget build(BuildContext context) {
    final onSurface = Theme.of(context).colorScheme.onSurface;
    final isClose = button == WindowButton.close;
    return _HoverPress(
      label: _tooltip(button, maximized),
      onTap: () => _press(context, button),
      builder: (hovered, pressed) {
        final active = hovered || pressed;
        final background = !active
            ? Colors.transparent
            : isClose
            ? _closeRed.withValues(alpha: pressed ? 0.8 : 1)
            : onSurface.withValues(alpha: pressed ? 0.12 : 0.08);
        return AnimatedContainer(
          duration: Motion.short,
          curve: Motion.curve,
          width: 46,
          height: double.infinity,
          color: background,
          child: Icon(_icon(button, maximized), size: 16, color: isClose && active ? Colors.white : color),
        );
      },
    );
  }
}

/// Small round buttons, as in GTK header bars.
class _GtkButton extends StatelessWidget {
  final WindowButton button;
  final bool maximized;
  final Color color;

  const _GtkButton({required this.button, required this.maximized, required this.color});

  @override
  Widget build(BuildContext context) {
    final onSurface = Theme.of(context).colorScheme.onSurface;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6),
      child: _HoverPress(
        label: _tooltip(button, maximized),
        onTap: () => _press(context, button),
        builder: (hovered, pressed) => AnimatedContainer(
          duration: Motion.short,
          curve: Motion.curve,
          width: 24,
          height: 24,
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: onSurface.withValues(alpha: pressed ? 0.24 : (hovered ? 0.16 : 0.08)),
          ),
          child: Icon(_icon(button, maximized), size: 14, color: color),
        ),
      ),
    );
  }
}

class _ResizeHandle extends StatelessWidget {
  final ResizeEdge edge;
  final double inset;

  const _ResizeHandle({required this.edge, required this.inset});

  static const _thickness = 6.0;
  static const _corner = 12.0;

  @override
  Widget build(BuildContext context) {
    final handle = MouseRegion(
      cursor: switch (edge) {
        ResizeEdge.top => SystemMouseCursors.resizeUp,
        ResizeEdge.bottom => SystemMouseCursors.resizeDown,
        ResizeEdge.left => SystemMouseCursors.resizeLeft,
        ResizeEdge.right => SystemMouseCursors.resizeRight,
        ResizeEdge.topLeft => SystemMouseCursors.resizeUpLeft,
        ResizeEdge.topRight => SystemMouseCursors.resizeUpRight,
        ResizeEdge.bottomLeft => SystemMouseCursors.resizeDownLeft,
        ResizeEdge.bottomRight => SystemMouseCursors.resizeDownRight,
      },
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (_) => context.read<WindowChrome>().startResize(edge),
      ),
    );
    return switch (edge) {
      ResizeEdge.top => Positioned(top: 0, left: inset, right: inset, height: _thickness, child: handle),
      ResizeEdge.bottom => Positioned(bottom: 0, left: inset, right: inset, height: _thickness, child: handle),
      ResizeEdge.left => Positioned(left: 0, top: inset, bottom: inset, width: _thickness, child: handle),
      ResizeEdge.right => Positioned(right: 0, top: inset, bottom: inset, width: _thickness, child: handle),
      ResizeEdge.topLeft => Positioned(top: 0, left: 0, width: _corner, height: _corner, child: handle),
      ResizeEdge.topRight => Positioned(top: 0, right: 0, width: _corner, height: _corner, child: handle),
      ResizeEdge.bottomLeft => Positioned(bottom: 0, left: 0, width: _corner, height: _corner, child: handle),
      ResizeEdge.bottomRight => Positioned(bottom: 0, right: 0, width: _corner, height: _corner, child: handle),
    };
  }
}
