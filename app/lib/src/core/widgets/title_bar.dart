import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../motion.dart';
import '../services/window_chrome.dart';

/// Adds the window buttons and resize handles over [child] while
/// [WindowChrome.isActive]. Goes in `MaterialApp.builder`, so the buttons stay
/// put while routes change underneath. Each page's [StashAppBar] is the title bar.
class WindowFrame extends StatelessWidget {
  final Widget child;

  const WindowFrame({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome>()
      ..setBackgroundColor(Theme.of(context).scaffoldBackgroundColor);
    if (!chrome.isActive) return child;
    final edges = chrome.maximized ? const <ResizeEdge>{} : chrome.resizeEdges;
    return Stack(
      children: [
        child,
        Positioned(
          top: 0,
          left: 0,
          child: _WindowButtons(side: chrome.buttonLayout.start, start: true),
        ),
        Positioned(
          top: 0,
          right: 0,
          child: _WindowButtons(side: chrome.buttonLayout.end, start: false),
        ),
        // Sides leave room for corner handles only when there are any.
        for (final edge in edges)
          _ResizeHandle(
            edge: edge,
            inset: edges.contains(ResizeEdge.topLeft) ? 12 : 0,
          ),
      ],
    );
  }
}

/// Holds pages that are only a part of the window. Their [StashAppBar] isn't
/// the title bar, and leaves [trailing] free for a button at its end.
class InsetPages extends InheritedWidget {
  final double trailing;

  const InsetPages({super.key, this.trailing = 0, required super.child});

  static InsetPages? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType();

  @override
  bool updateShouldNotify(InsetPages old) => trailing != old.trailing;
}

/// An [AppBar] that doubles as the window title bar while the app draws its
/// own: it leaves room for the window buttons, and its empty space and title
/// drag the window.
class StashAppBar extends StatelessWidget implements PreferredSizeWidget {
  final Widget? title;
  final Widget? leading;
  final List<Widget>? actions;
  final PreferredSizeWidget? bottom;

  /// Off for interactive titles, like a search field, which need their own drags.
  final bool dragByTitle;

  final bool _empty;

  const StashAppBar({
    super.key,
    this.title,
    this.leading,
    this.actions,
    this.bottom,
    this.dragByTitle = true,
  }) : _empty = false;

  const StashAppBar._empty()
    : title = null,
      leading = null,
      actions = null,
      bottom = null,
      dragByTitle = false,
      _empty = true;

  /// A bar to drag the window by, for pages without an app bar. Null with the system title bar.
  static PreferredSizeWidget? windowOnly(BuildContext context) =>
      context.watch<WindowChrome?>()?.isActive ?? false
      ? const StashAppBar._empty()
      : null;

  /// An [AppBar]'s own, which [Scaffold] sizes by the theme's toolbar height.
  @override
  Size get preferredSize => AppBar(bottom: bottom).preferredSize;

  @override
  Widget build(BuildContext context) {
    if (InsetPages.maybeOf(context) case final inset?) {
      return AppBar(
        title: title,
        leading: leading,
        actions: [
          ...?actions,
          SizedBox(width: inset.trailing),
        ],
        bottom: bottom,
      );
    }
    // Nullable, so pages also build without the provider (tests).
    final chrome = context.watch<WindowChrome?>();
    if (chrome == null || !chrome.isActive) {
      return AppBar(
        title: title,
        leading: leading,
        actions: actions,
        bottom: bottom,
      );
    }
    final media = MediaQuery.of(context);
    final padding = media.padding;
    final buttons = windowButtonInsets(context);
    final bar = AppBar(
      title: title == null || !dragByTitle
          ? title
          : WindowDragArea(child: title),
      leading: leading,
      automaticallyImplyLeading: !_empty,
      actions: actions,
      bottom: bottom,
      backgroundColor: _empty ? Colors.transparent : null,
      scrolledUnderElevation: _empty ? 0 : null,
      // Behind the toolbar, so the toolbar's own buttons get their taps undelayed.
      flexibleSpace: const WindowDragArea(),
    );
    // AppBar insets its contents by the padding, which keeps them clear of the window buttons.
    return MediaQuery(
      data: media.copyWith(
        padding: padding.copyWith(
          left: padding.left + buttons.left,
          right: padding.right + buttons.right,
        ),
      ),
      child: bar,
    );
  }
}

/// The height of a desktop title bar the app draws.
const titleBarHeight = 48.0;

/// Room the window buttons take at each side of the title bar, whoever draws
/// them. Zero with the system title bar.
EdgeInsets windowButtonInsets(BuildContext context) {
  // Nullable, so pages also build without the provider (tests).
  final chrome = context.watch<WindowChrome?>();
  if (chrome == null || !chrome.isActive) return EdgeInsets.zero;
  return EdgeInsets.only(
    left:
        chrome.systemButtonsWidth +
        _WindowButtons.widthOf(context, chrome.buttonLayout.start),
    right: _WindowButtons.widthOf(context, chrome.buttonLayout.end),
  );
}

/// Empty title bar space, or a title: drags the window, while the app draws
/// the title bar.
class WindowDragArea extends StatelessWidget {
  final Widget? child;

  const WindowDragArea({super.key, this.child});

  @override
  Widget build(BuildContext context) {
    final chrome = context.watch<WindowChrome?>();
    if (chrome == null || !chrome.isActive) {
      return child ?? const SizedBox.shrink();
    }
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      // On pan, not pointer down: a press with no movement stays a
      // (double) tap for Flutter instead of entering the native move loop.
      onPanStart: (_) => chrome.startDrag(),
      onDoubleTap: chrome.toggleMaximize,
      onSecondaryTap: chrome.showWindowMenu,
      child: child,
    );
  }
}

bool get _gtkStyle => defaultTargetPlatform == TargetPlatform.linux;

double _toolbarHeight(BuildContext context) =>
    Theme.of(context).appBarTheme.toolbarHeight ?? kToolbarHeight;

class _WindowButtons extends StatelessWidget {
  final List<WindowButton> side;
  final bool start;

  const _WindowButtons({required this.side, required this.start});

  static const _gtkWidth = 36.0;
  static const _gtkEdge = 6.0;

  /// Windows buttons are square, as tall as the toolbar.
  static double widthOf(BuildContext context, List<WindowButton> side) {
    if (side.isEmpty) return 0;
    return _gtkStyle
        ? side.length * _gtkWidth + _gtkEdge
        : side.length * _toolbarHeight(context);
  }

  @override
  Widget build(BuildContext context) {
    if (side.isEmpty) return const SizedBox.shrink();
    final chrome = context.watch<WindowChrome>();
    final onSurface = Theme.of(context).colorScheme.onSurface;
    final color = chrome.focused ? onSurface : onSurface.withValues(alpha: 0.5);
    final height = _toolbarHeight(context);
    final row = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final button in side)
          _gtkStyle
              ? _GtkButton(
                  button: button,
                  maximized: chrome.maximized,
                  color: color,
                )
              : _WindowsButton(
                  button: button,
                  maximized: chrome.maximized,
                  color: color,
                  size: height,
                ),
      ],
    );
    // Above the navigator, so there's no Material to give the glyphs a text style.
    return Material(
      type: MaterialType.transparency,
      child: SizedBox(
        // Full toolbar height, so the buttons line up with the app bar's actions.
        height: height,
        child: _gtkStyle
            ? Padding(
                padding: EdgeInsets.only(
                  left: start ? _gtkEdge : 0,
                  right: start ? 0 : _gtkEdge,
                ),
                child: row,
              )
            : row,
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

/// Hover and press state for the window buttons, which can't use ink: they
/// sit above the navigator's overlay.
class _HoverPress extends StatefulWidget {
  final String label;
  final VoidCallback onTap;
  final Widget Function(bool hovered, bool pressed) builder;

  const _HoverPress({
    required this.label,
    required this.onTap,
    required this.builder,
  });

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

/// Square buttons as tall as the title bar, with the system caption glyphs.
class _WindowsButton extends StatelessWidget {
  final WindowButton button;
  final bool maximized;
  final Color color;
  final double size;

  const _WindowsButton({
    required this.button,
    required this.maximized,
    required this.color,
    required this.size,
  });

  static const _closeRed = Color(0xFFC42B1C);

  // Codepoints in Segoe Fluent Icons (Windows 11) and Segoe MDL2 Assets (Windows 10).
  static String _glyph(WindowButton button, bool maximized) => switch (button) {
    WindowButton.minimize => '',
    WindowButton.maximize => maximized ? '' : '',
    WindowButton.close => '',
  };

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
          width: size,
          height: size,
          color: background,
          alignment: Alignment.center,
          child: Text(
            _glyph(button, maximized),
            style: TextStyle(
              fontFamily: 'Segoe Fluent Icons',
              fontFamilyFallback: const ['Segoe MDL2 Assets'],
              fontSize: 10,
              color: isClose && active ? Colors.white : color,
            ),
          ),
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

  const _GtkButton({
    required this.button,
    required this.maximized,
    required this.color,
  });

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
            color: onSurface.withValues(
              alpha: pressed ? 0.24 : (hovered ? 0.16 : 0.08),
            ),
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
      ResizeEdge.top => Positioned(
        top: 0,
        left: inset,
        right: inset,
        height: _thickness,
        child: handle,
      ),
      ResizeEdge.bottom => Positioned(
        bottom: 0,
        left: inset,
        right: inset,
        height: _thickness,
        child: handle,
      ),
      ResizeEdge.left => Positioned(
        left: 0,
        top: inset,
        bottom: inset,
        width: _thickness,
        child: handle,
      ),
      ResizeEdge.right => Positioned(
        right: 0,
        top: inset,
        bottom: inset,
        width: _thickness,
        child: handle,
      ),
      ResizeEdge.topLeft => Positioned(
        top: 0,
        left: 0,
        width: _corner,
        height: _corner,
        child: handle,
      ),
      ResizeEdge.topRight => Positioned(
        top: 0,
        right: 0,
        width: _corner,
        height: _corner,
        child: handle,
      ),
      ResizeEdge.bottomLeft => Positioned(
        bottom: 0,
        left: 0,
        width: _corner,
        height: _corner,
        child: handle,
      ),
      ResizeEdge.bottomRight => Positioned(
        bottom: 0,
        right: 0,
        width: _corner,
        height: _corner,
        child: handle,
      ),
    };
  }
}
