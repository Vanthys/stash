import 'dart:math' show min;
import 'dart:ui' show lerpDouble;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/motion.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/shortcuts.dart';
import 'compose_draft.dart';
import 'compose_parts.dart';

/// Whether a compose sheet is showing, so the tray and paste don't stack a
/// second one.
bool get composeSheetOpen => _openSheets > 0;
int _openSheets = 0;

/// As wide as a sheet gets before it's fullscreen.
const _sheetWidth = 640.0;

/// Opens compose, with [text] already filled in.
Future<void> showComposeSheet(BuildContext context, {String text = ''}) async {
  _openSheets++;
  try {
    await showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      // The sheet draws itself, as it changes on the way to fullscreen.
      backgroundColor: Colors.transparent,
      elevation: 0,
      constraints: const BoxConstraints(),
      builder: (_) => _ComposeSheet(
        initialText: text,
        groupId: context.read<ItemsModel>().query.groupId,
      ),
    );
  } finally {
    _openSheets--;
  }
}

/// A new item, as tall as its text needs, or fullscreen for longer ones.
class _ComposeSheet extends StatefulWidget {
  final String initialText;
  final String? groupId;

  const _ComposeSheet({required this.initialText, required this.groupId});

  @override
  State<_ComposeSheet> createState() => _ComposeSheetState();
}

class _ComposeSheetState extends State<_ComposeSheet>
    with SingleTickerProviderStateMixin {
  late final _draft = ComposeDraft(
    text: widget.initialText,
    groupId: widget.groupId,
  );

  /// From 0, as tall as the text needs, to 1, fullscreen.
  late final _growth = AnimationController(
    vsync: this,
    duration: Motion.medium,
  );
  late final _height = CurvedAnimation(
    parent: _growth,
    curve: Motion.curve,
    reverseCurve: Motion.curve.flipped,
  );
  bool _fullscreen = false;

  @override
  void dispose() {
    _height.dispose();
    _growth.dispose();
    _draft.dispose();
    super.dispose();
  }

  void _setFullscreen(bool on) {
    setState(() => _fullscreen = on);
    on ? _growth.forward() : _growth.reverse();
  }

  Future<void> _leave() async {
    if (_fullscreen && !_draft.busy) {
      _setFullscreen(false);
    } else if (await _draft.leave(context) && mounted) {
      Navigator.of(context).pop();
    }
  }

  void _submit() =>
      submitDraft(context, _draft, onAdded: Navigator.of(context).pop);

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([_draft, _draft.text]),
    builder: (context, child) => PopScope(
      canPop: !_fullscreen && !_draft.busy && !_draft.dirty,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _leave();
      },
      child: child!,
    ),
    child: CallbackShortcuts(
      bindings: {
        commandKey(LogicalKeyboardKey.enter): _submit,
        commandKey(LogicalKeyboardKey.keyS): _submit,
      },
      child: LayoutBuilder(
        builder: (context, constraints) {
          // The route takes the top inset out of the MediaQuery.
          final top = MediaQueryData.fromView(View.of(context)).padding.top;
          final bottom =
              MediaQuery.viewInsetsOf(context).bottom +
              MediaQuery.paddingOf(context).bottom;
          return _surface(
            width: constraints.maxWidth,
            top: top,
            bottom: bottom,
            child: ListenableBuilder(
              listenable: _draft,
              builder: (context, _) =>
                  _form(context, constraints.maxHeight - top - bottom),
            ),
          );
        },
      ),
    ),
  );

  /// Around the form: a sheet with an edge that turns into a page.
  Widget _surface({
    required double width,
    required double top,
    required double bottom,
    required Widget child,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final sides = MediaQuery.paddingOf(context);
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      excludeFromSemantics: true,
      onTap: () => Navigator.of(context).maybePop(),
      child: Align(
        alignment: Alignment.bottomCenter,
        heightFactor: 1,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onTap: () {},
          child: AnimatedBuilder(
            animation: _height,
            builder: (context, child) {
              final t = _height.value;
              final radius = BorderRadius.vertical(
                top: Radius.lerp(Corners.window.topLeft, Radius.zero, t)!,
              );
              return Container(
                width: lerpDouble(min(width, _sheetWidth), width, t),
                decoration: ShapeDecoration(
                  shape: RoundedRectangleBorder(
                    borderRadius: radius,
                    side: BorderSide(
                      color: scheme.outline.withValues(alpha: 0.6),
                      strokeAlign: BorderSide.strokeAlignOutside,
                    ),
                  ),
                ),
                child: Material(
                  color: Color.lerp(
                    scheme.surfaceContainerLow,
                    scheme.surface,
                    t,
                  ),
                  borderRadius: radius,
                  clipBehavior: Clip.antiAlias,
                  child: Padding(
                    padding: EdgeInsets.only(
                      left: sides.left * t,
                      top: top * t,
                      right: sides.right * t,
                      bottom: bottom,
                    ),
                    child: child,
                  ),
                ),
              );
            },
            child: child,
          ),
        ),
      ),
    );
  }

  Widget _form(BuildContext context, double room) {
    // With a keyboard on a phone held sideways, the text needs all the room.
    final cramped = room < 220;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (!cramped)
          SizeTransition(
            sizeFactor: ReverseAnimation(_height),
            child: Center(
              child: Container(
                width: 32,
                height: 4,
                margin: const EdgeInsets.only(top: 12),
                decoration: BoxDecoration(
                  color: Theme.of(context).colorScheme.outline,
                  borderRadius: Corners.part,
                ),
              ),
            ),
          ),
        Padding(
          padding: const EdgeInsets.fromLTRB(24, 12, 16, 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  composeTitle(context, _draft),
                  style: Theme.of(context).textTheme.titleLarge,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              IconButton(
                tooltip: _fullscreen ? 'Exit fullscreen' : 'Fullscreen',
                icon: Icon(
                  _fullscreen ? Icons.close_fullscreen : Icons.open_in_full,
                  size: 20,
                ),
                onPressed: () => _setFullscreen(!_fullscreen),
              ),
              const SizedBox(width: 8),
              ComposeAddButton(draft: _draft, onPressed: _submit),
            ],
          ),
        ),
        Flexible(
          // Keeps the focus as what's around it comes and goes.
          key: const ValueKey('text'),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(24, 8, 24, 12),
            child: AnimatedBuilder(
              animation: _height,
              builder: (context, child) {
                final line = MediaQuery.textScalerOf(context).scale(24);
                return ConstrainedBox(
                  constraints: BoxConstraints(
                    minHeight: lerpDouble(3 * line, room, _height.value)!,
                    maxHeight: lerpDouble(8 * line, room, _height.value)!,
                  ),
                  child: child,
                );
              },
              child: ComposeField(draft: _draft),
            ),
          ),
        ),
        if (!cramped)
          ConstrainedBox(
            constraints: BoxConstraints(maxHeight: room * 0.4),
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: ComposeOptions(draft: _draft),
            ),
          ),
      ],
    );
  }
}
