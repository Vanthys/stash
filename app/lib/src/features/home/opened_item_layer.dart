import 'dart:math';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/shortcuts.dart';
import '../../core/widgets/title_bar.dart';
import '../compose/compose_pane.dart';
import 'attachment_viewer.dart';
import 'card_cursor.dart';
import 'home_sidebar.dart' show placeTitle;
import 'item_card.dart';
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
  final Opened opened;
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

  /// Fills the window like a page: left by going back, not by an X, which
  /// would sit right next to the window's own.
  bool get _isPage => widget.wide && widget.place == ItemPlace.fullscreen;

  /// Long lines are hard to read, so a page gets wide margins.
  double get _margin => _isPage ? max(16, (widget.width - _textWidth) / 2) : 16;
  static const _textWidth = 760.0;

  void _close() => context.read<ItemOpener>().close(context);

  /// Leaves fullscreen first, then the edit, then the item.
  void _onEscape() {
    if (_isPage) {
      context.read<DesktopLayout>().exitFullscreen();
    } else if (widget.opened case OpenedItem(:final edit) when edit.editing) {
      edit.leaveEditing(context);
    } else {
      _close();
    }
  }

  /// The next or previous card's item, in the same place.
  void _openNext(ItemView item, int step) {
    final next = context.read<CardCursor>().itemFrom(item.id, step);
    if (next != null) openItem(context, next);
  }

  Future<void> _remove(ItemView item) async {
    if (await confirmRemoveItem(context, item.id) && mounted) _close();
  }

  Map<ShortcutActivator, VoidCallback> _keys(ItemView item) => {
    const SingleActivator(LogicalKeyboardKey.keyE): () =>
        openItem(context, item, edit: true),
    for (final key in deleteKeys) SingleActivator(key): () => _remove(item),
    const SingleActivator(LogicalKeyboardKey.arrowDown, alt: true): () =>
        _openNext(item, 1),
    const SingleActivator(LogicalKeyboardKey.arrowUp, alt: true): () =>
        _openNext(item, -1),
  };

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event.logicalKey == LogicalKeyboardKey.escape) {
      if (event is KeyDownEvent) _onEscape();
      return KeyEventResult.handled;
    }
    return switch (widget.opened) {
      OpenedItem(:final item, :final edit) when widget.wide && !edit.editing =>
        runShortcut(_keys(item), event),
      // Writing needs the rest for itself.
      _ => KeyEventResult.ignored,
    };
  }

  @override
  Widget build(BuildContext context) {
    final textPadding = EdgeInsets.symmetric(horizontal: _margin, vertical: 16);
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onKeyEvent: _onKey,
      child: FocusScope(
        node: _focus,
        child: switch (widget.opened) {
          OpenedDraft(:final draft) => ComposePane(
            draft: draft,
            frame: _frame,
            onAdded: context.read<ItemOpener>().done,
            textPadding: textPadding,
            namesPlace: _isPage,
          ),
          OpenedItem(:final item, attachmentOnly: true) => AttachmentViewer(
            itemId: item.id,
            attachments: item.attachments,
            frame: _frame,
          ),
          OpenedItem(:final item, :final edit) => ItemViewer(
            item: item,
            controller: edit,
            frame: _frame,
            onClose: _close,
            textPadding: textPadding,
            quietStatus: _isPage,
          ),
        },
      ),
    );
  }

  /// Whether the status goes in the header. A page has it above the text.
  bool get _statusInHeader => !_isPage && widget.width >= 700;

  /// The same widgets for every place, so the body keeps its state.
  Widget _frame(BuildContext context, ViewerBar bar, Widget body) {
    final scheme = Theme.of(context).colorScheme;
    final fullscreen = widget.place == ItemPlace.fullscreen;
    return Material(
      color: fullscreen ? scheme.surface : scheme.surfaceContainerLow,
      elevation: widget.place == ItemPlace.modal ? 6 : 0,
      borderRadius: widget.place == ItemPlace.modal
          ? Corners.window
          : BorderRadius.zero,
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          _header(context, bar, fullscreen: fullscreen),
          Expanded(
            child: ViewerStatusRow(
              status: _statusInHeader ? null : bar.status,
              padding: _isPage
                  ? EdgeInsets.fromLTRB(_margin, 24, _margin, 0)
                  : const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              divided: !_isPage,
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
    final layout = context.read<DesktopLayout>();
    final buttons = fullscreen ? windowButtonInsets(context) : EdgeInsets.zero;
    final scheme = Theme.of(context).colorScheme;
    final leading = _isPage
        ? TextButton.icon(
            style: TextButton.styleFrom(
              foregroundColor: scheme.onSurfaceVariant,
              padding: const EdgeInsets.symmetric(horizontal: 12),
            ),
            icon: const Icon(Icons.arrow_back, size: 20),
            label: Text(
              context.select<ItemsModel, String>(placeTitle),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            onPressed: _close,
          )
        : widget.wide || bar.editing
        ? null
        : IconButton(
            tooltip: 'Back',
            icon: const Icon(Icons.arrow_back),
            onPressed: _close,
          );
    // On a page, a note's own heading is title enough.
    final titled =
        !_isPage ||
        switch (widget.opened) {
          OpenedItem(:final item) => item.attachments.isNotEmpty,
          OpenedDraft() => true,
        };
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
                Expanded(
                  child: Row(
                    children: [
                      if (leading != null) ...[
                        Flexible(child: leading),
                        const SizedBox(width: 8),
                      ],
                      if (titled) Flexible(child: title),
                      if (bar.status case final status?
                          when _statusInHeader) ...[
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
                  if (_isPage)
                    _viewButton(
                      'Exit fullscreen',
                      Icons.fullscreen_exit,
                      layout.exitFullscreen,
                    )
                  else ...[
                    for (final (place, icon, tooltip) in _places)
                      if (place != widget.place)
                        _viewButton(
                          tooltip,
                          icon,
                          () => layout.setItemPlace(place),
                        ),
                    // Stays put while editing; asks before losing changes.
                    _viewButton('Close', Icons.close, _close),
                  ],
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _viewButton(String tooltip, IconData icon, VoidCallback onPressed) =>
      IconButton(
        tooltip: tooltip,
        icon: Icon(icon, size: 20),
        color: Theme.of(context).colorScheme.onSurfaceVariant,
        onPressed: onPressed,
      );

  static const _places = [
    (ItemPlace.modal, Icons.web_asset_outlined, 'Show over the cards'),
    (ItemPlace.side, Icons.view_sidebar_outlined, 'Show to the side'),
    (ItemPlace.fullscreen, Icons.fullscreen, 'Fullscreen'),
  ];
}
