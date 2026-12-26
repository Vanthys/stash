import 'dart:math';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/desktop_layout.dart';
import '../../core/widgets/title_bar.dart';
import 'attachment_viewer.dart';
import 'item_opener.dart';
import 'item_viewer.dart';
import 'viewer_frame.dart';

/// Shows the open item over [child], or next to its cards.
///
/// The viewer stays the same widget wherever it goes, only its place changes.
/// So an edit, a scroll position or a playing video carries on.
class OpenedItemLayer extends StatelessWidget {
  /// False once the window got too narrow for more than the item.
  final bool wide;

  /// The width of the side pane, whose room [child] leaves free.
  final double sideWidth;
  final Widget child;

  const OpenedItemLayer({
    super.key,
    required this.wide,
    required this.sideWidth,
    required this.child,
  });

  static const _modalSize = Size(860, 660);

  @override
  Widget build(BuildContext context) {
    final opener = context.watch<ItemOpener>();
    final layout = context.watch<DesktopLayout>();
    final opened = opener.current;
    final place = wide ? layout.itemPlace : ItemPlace.fullscreen;
    return LayoutBuilder(
      builder: (context, box) {
        final window = box.biggest;
        final rect = switch (place) {
          ItemPlace.modal => Rect.fromCenter(
            center: window.center(Offset.zero),
            // Stays clear of the window buttons.
            width: min(_modalSize.width, window.width - 64),
            height: min(_modalSize.height, window.height - 2 * titleBarHeight),
          ),
          ItemPlace.side => Rect.fromLTRB(
            window.width - sideWidth,
            titleBarHeight,
            window.width,
            window.height,
          ),
          ItemPlace.fullscreen => Offset.zero & window,
        };
        return Stack(
          children: [
            Positioned.fill(
              child: ExcludeFocus(
                excluding: opened != null && place != ItemPlace.side,
                child: child,
              ),
            ),
            if (opened != null && place == ItemPlace.modal) ...[
              Positioned.fill(
                child: ModalBarrier(
                  color: Colors.black54,
                  onDismiss: () => opener.close(context),
                ),
              ),
              const Positioned(
                top: 0,
                left: 0,
                right: 0,
                height: titleBarHeight,
                child: WindowDragArea(),
              ),
            ],
            if (opened != null)
              Positioned.fromRect(
                key: ObjectKey(opened),
                rect: rect,
                child: _OpenedItemView(
                  opened: opened,
                  place: place,
                  wide: wide,
                  width: rect.width,
                ),
              ),
            if (opened != null && place == ItemPlace.side)
              Positioned(
                left: rect.left - 4,
                top: rect.top,
                bottom: 0,
                width: 8,
                child: MouseRegion(
                  cursor: SystemMouseCursors.resizeColumn,
                  child: GestureDetector(
                    key: const ValueKey('side pane divider'),
                    behavior: HitTestBehavior.translucent,
                    onHorizontalDragUpdate: (details) => layout.setSideWidth(
                      window.width - details.globalPosition.dx,
                    ),
                    onHorizontalDragEnd: (_) => layout.saveSideWidth(),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

class _OpenedItemView extends StatefulWidget {
  final OpenedItem opened;
  final ItemPlace place;
  final bool wide;
  final double width;

  const _OpenedItemView({
    required this.opened,
    required this.place,
    required this.wide,
    required this.width,
  });

  @override
  State<_OpenedItemView> createState() => _OpenedItemViewState();
}

class _OpenedItemViewState extends State<_OpenedItemView> {
  final _focus = FocusScopeNode(debugLabel: 'opened item');

  @override
  void initState() {
    super.initState();
    // The cards had the focus, so autofocus alone wouldn't take it.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  /// Long lines are hard to read, so a whole window gets wide margins.
  EdgeInsets get _textPadding =>
      widget.wide && widget.place == ItemPlace.fullscreen
      ? EdgeInsets.symmetric(
          horizontal: max(16, (widget.width - _textWidth) / 2),
          vertical: 40,
        )
      : const EdgeInsets.all(16);
  static const _textWidth = 760.0;

  void _close() => context.read<ItemOpener>().close(context);

  /// Leaves the edit first, then the item.
  void _onEscape() {
    final edit = widget.opened.edit;
    if (edit.editing) {
      edit.leaveEditing(context);
    } else {
      _close();
    }
  }

  @override
  Widget build(BuildContext context) {
    final OpenedItem(:item, :attachmentOnly, :edit) = widget.opened;
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.escape): _onEscape},
      child: FocusScope(
        node: _focus,
        child: attachmentOnly
            ? AttachmentViewer(
                itemId: item.id,
                attachments: item.attachments,
                frame: _frame,
              )
            : ItemViewer(
                item: item,
                controller: edit,
                frame: _frame,
                onClose: _close,
                textPadding: _textPadding,
              ),
      ),
    );
  }

  /// Whether the status fits in the header.
  bool get _roomy => widget.width >= 700;

  /// The same widgets for every place, so the body keeps its state.
  Widget _frame(BuildContext context, ViewerBar bar, Widget body) {
    final scheme = Theme.of(context).colorScheme;
    final fullscreen = widget.place == ItemPlace.fullscreen;
    return Material(
      color: fullscreen ? scheme.surface : scheme.surfaceContainerLow,
      elevation: widget.place == ItemPlace.modal ? 6 : 0,
      borderRadius: BorderRadius.circular(
        widget.place == ItemPlace.modal ? 16 : 0,
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          _header(context, bar, fullscreen: fullscreen),
          Expanded(
            child: ViewerStatusRow(
              status: _roomy ? null : bar.status,
              body: body,
            ),
          ),
        ],
      ),
    );
  }

  Widget _header(
    BuildContext context,
    ViewerBar bar, {
    required bool fullscreen,
  }) {
    final buttons = fullscreen ? windowButtonInsets(context) : EdgeInsets.zero;
    final scheme = Theme.of(context).colorScheme;
    final leading = widget.wide || bar.editing
        ? null
        : IconButton(
            tooltip: 'Back',
            icon: const Icon(Icons.arrow_back),
            onPressed: _close,
          );
    // Lets the window be dragged by it.
    final title = IgnorePointer(
      child: DefaultTextStyle.merge(
        style: Theme.of(context).textTheme.titleMedium,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        child: bar.title,
      ),
    );
    return SizedBox(
      height: titleBarHeight,
      child: Stack(
        fit: StackFit.expand,
        children: [
          if (fullscreen) const WindowDragArea(),
          Padding(
            padding: EdgeInsets.only(
              left: buttons.left + (leading == null ? 16 : 4),
              right: buttons.right + 4,
            ),
            child: Row(
              children: [
                if (leading != null) ...[leading, const SizedBox(width: 8)],
                Expanded(
                  child: Row(
                    children: [
                      Flexible(child: title),
                      if (bar.status case final status? when _roomy) ...[
                        const SizedBox(width: 16),
                        status,
                      ],
                    ],
                  ),
                ),
                if (bar.editing) ...[
                  TextButton(
                    onPressed: bar.onCancel,
                    child: const Text('Cancel'),
                  ),
                  const SizedBox(width: 8),
                ],
                ...bar.actions,
                if (widget.wide) ...[
                  // What follows is about the view, not the item.
                  SizedBox(
                    height: 20,
                    child: VerticalDivider(
                      width: 17,
                      color: scheme.outlineVariant,
                    ),
                  ),
                  for (final (place, icon, tooltip) in _places)
                    if (place != widget.place)
                      IconButton(
                        tooltip: tooltip,
                        icon: Icon(icon, size: 20),
                        color: scheme.onSurfaceVariant,
                        onPressed: () =>
                            context.read<DesktopLayout>().setItemPlace(place),
                      ),
                  // Stays put while editing; asks before losing changes.
                  IconButton(
                    tooltip: 'Close',
                    icon: const Icon(Icons.close, size: 20),
                    color: scheme.onSurfaceVariant,
                    onPressed: _close,
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  static const _places = [
    (ItemPlace.modal, Icons.web_asset_outlined, 'Show over the cards'),
    (ItemPlace.side, Icons.view_sidebar_outlined, 'Show to the side'),
    (ItemPlace.fullscreen, Icons.fullscreen, 'Fullscreen'),
  ];
}
