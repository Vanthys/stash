import 'dart:math' show max;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/ui/actions.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/shortcuts.dart';
import '../../core/ui/snack.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'attachment_tile.dart';
import 'burn_badge.dart';
import 'item_status.dart';
import 'item_viewer_controller.dart';
import 'link_preview_card.dart';
import 'math_selection.dart';
import 'note_markdown.dart';
import 'note_source.dart';
import 'note_syntax.dart';
import 'viewer_frame.dart';

/// An item in a page of its own.
class ItemViewerPage extends StatefulWidget {
  final ItemView item;
  final bool startEditing;
  const ItemViewerPage({
    super.key,
    required this.item,
    this.startEditing = false,
  });

  @override
  State<ItemViewerPage> createState() => _ItemViewerPageState();
}

class _ItemViewerPageState extends State<ItemViewerPage> {
  final _controller = ItemViewerController();

  @override
  void initState() {
    super.initState();
    if (widget.startEditing) {
      final items = context.read<ItemsModel>();
      _controller.startEditing(
        (items.itemById(widget.item.id) ?? widget.item).text,
      );
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _controller,
      builder: (context, child) => PopScope(
        canPop: !_controller.dirty,
        onPopInvokedWithResult: (didPop, _) async {
          if (didPop) return;
          if (await _controller.leaveEditing(context) && context.mounted) {
            Navigator.of(context).pop();
          }
        },
        child: child!,
      ),
      child: ItemViewer(
        item: widget.item,
        controller: _controller,
        frame: viewerPageFrame,
        onClose: () => Navigator.of(context).maybePop(),
      ),
    );
  }
}

/// An item's text and attachments, in any [frame]. The text is editable;
/// attachments are fixed once sent.
class ItemViewer extends StatefulWidget {
  final ItemView item;
  final ItemViewerController controller;
  final ViewerFrame frame;

  /// Leaves the viewer, once its item is gone.
  final VoidCallback onClose;

  /// Around the text, which scrolls through the vertical part.
  final EdgeInsets textPadding;

  /// Shows the item's status as small text instead of a chip.
  final bool quietStatus;

  const ItemViewer({
    super.key,
    required this.item,
    required this.controller,
    required this.frame,
    required this.onClose,
    this.textPadding = const EdgeInsets.all(16),
    this.quietStatus = false,
  });

  @override
  State<ItemViewer> createState() => _ItemViewerState();
}

class _ItemViewerState extends State<ItemViewer> {
  bool _saving = false;

  /// Where the attachments of [_locatedItem] are, by blob id.
  Future<Map<String, AttachmentLocation>>? _locations;
  ItemView? _locatedItem;

  ItemViewerController get _controller => widget.controller;

  /// `widget.item` goes stale on edits; falls back to it once removed.
  ItemView get _item =>
      context.read<ItemsModel>().itemById(widget.item.id) ?? widget.item;

  bool get _removed =>
      context.read<ItemsModel>().itemById(widget.item.id) == null;

  String get _text => _item.text;

  Future<void> _saveEdit() async {
    final text = _controller.text!.text;
    if (!_controller.dirty) {
      _controller.stopEditing();
      return;
    }
    // Saving is last-write-wins on the whole text.
    if (!_removed &&
        _text != _controller.base &&
        !await confirm(
          context,
          title: 'Changed elsewhere',
          content: 'This text was edited on another device while you were editing. Saving replaces that version with yours.',
          confirmLabel: 'Overwrite',
        )) {
      return;
    }
    if (!mounted) return;
    setState(() => _saving = true);
    try {
      final saved = await context.read<ItemsModel>().editText(
        widget.item.id,
        text,
      );
      if (!mounted) return;
      if (saved) {
        _controller.stopEditing();
      } else {
        context.showSnack(
          'This item was deleted, so your changes could not be saved',
        );
      }
    } on ApiError catch (e) {
      if (mounted) context.showSnack(e.message);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<ItemsModel>();
    final item = _item;
    // Asked again when the item changes: a fetched attachment upserts it.
    if (!identical(item, _locatedItem) && item.attachments.isNotEmpty) {
      _locatedItem = item;
      _locations = service
          .attachmentLocations(item.id)
          .catchError((Object _) => <String, AttachmentLocation>{});
    }
    return ListenableBuilder(
      listenable: _controller,
      builder: (context, _) => _controller.editing
          ? _editor(context, item)
          : CallbackShortcuts(
              bindings: _zoomBindings(),
              child: Focus(
                autofocus: true,
                child: _viewer(context, service, item, _removed),
              ),
            ),
    );
  }

  Widget _editor(BuildContext context, ItemView item) {
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.keyS, control: true): () {
          if (!_saving) _saveEdit();
        },
        const SingleActivator(LogicalKeyboardKey.keyS, meta: true): () {
          if (!_saving) _saveEdit();
        },
        ..._zoomBindings(),
      },
      child: widget.frame(
        context,
        ViewerBar(
          editing: true,
          onCancel: _saving ? null : () => _controller.leaveEditing(context),
          status: _status(context, item),
          title: Text(item.attachments.isEmpty ? 'Edit note' : 'Edit text'),
          actions: [
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: _saving
                  ? const Padding(
                      padding: EdgeInsets.all(12),
                      child: SizedBox.square(
                        dimension: 20,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      ),
                    )
                  : Tooltip(
                      message: isDesktop ? commandLabel('S') : '',
                      child: FilledButton(
                        onPressed: _controller.dirty ? _saveEdit : null,
                        child: const Text('Save'),
                      ),
                    ),
            ),
          ],
        ),
        Padding(
          // As in the viewer, so starting an edit doesn't move the text.
          padding: widget.textPadding + const EdgeInsets.only(top: 8),
          child: NoteTextScale(
            child: NoteSourceField(
              controller: _controller.text!,
              child: TextField(
                controller: _controller.text,
                inputFormatters: const [ListContinuation(), PasteAsMarkdown()],
                autofocus: true,
                style: isDesktop
                    ? Theme.of(context).textTheme.bodyMedium
                    : null,
                enabled: !_saving,
                expands: true,
                maxLines: null,
                keyboardType: TextInputType.multiline,
                textAlignVertical: TextAlignVertical.top,
                decoration: InputDecoration.collapsed(
                  hintText: item.attachments.isEmpty
                      ? 'Write a note'
                      : 'Add a note',
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  /// Ctrl (Cmd on macOS) with plus, minus and 0 resize the note.
  Map<ShortcutActivator, VoidCallback> _zoomBindings() {
    final settings = context.read<ThemeSettings>();
    void zoomIn() => settings.stepNoteTextScale(1);
    void zoomOut() => settings.stepNoteTextScale(-1);
    void reset() => settings.stepNoteTextScale(0);
    return {
      for (final mac in [false, true]) ...{
        SingleActivator(LogicalKeyboardKey.equal, control: !mac, meta: mac):
            zoomIn,
        SingleActivator(LogicalKeyboardKey.add, control: !mac, meta: mac):
            zoomIn,
        SingleActivator(
          LogicalKeyboardKey.add,
          control: !mac,
          meta: mac,
          shift: true,
        ): zoomIn,
        SingleActivator(
          LogicalKeyboardKey.equal,
          control: !mac,
          meta: mac,
          shift: true,
        ): zoomIn,
        SingleActivator(LogicalKeyboardKey.numpadAdd, control: !mac, meta: mac):
            zoomIn,
        SingleActivator(LogicalKeyboardKey.minus, control: !mac, meta: mac):
            zoomOut,
        SingleActivator(
          LogicalKeyboardKey.numpadSubtract,
          control: !mac,
          meta: mac,
        ): zoomOut,
        SingleActivator(LogicalKeyboardKey.digit0, control: !mac, meta: mac):
            reset,
        SingleActivator(LogicalKeyboardKey.numpad0, control: !mac, meta: mac):
            reset,
      },
    };
  }

  String _title(ItemView item) {
    if (item.attachments.isEmpty) {
      return item.kind == ItemKind.link ? 'Link' : 'Note';
    }
    if (item.attachments.length == 1) return item.attachments.single.name;
    return '${item.attachments.length} files';
  }

  Widget _viewer(
    BuildContext context,
    ItemsModel service,
    ItemView item,
    bool removed,
  ) {
    return widget.frame(
      context,
      ViewerBar(
        title: Text(_title(item), overflow: TextOverflow.ellipsis),
        status: _status(context, item),
        actions: [
          if (!removed)
            IconButton(
              tooltip: item.attachments.isEmpty ? 'Edit' : 'Edit text',
              icon: const Icon(Icons.edit_outlined),
              onPressed: () => _controller.startEditing(_text),
            ),
          if (item.text.isNotEmpty)
            IconButton(
              tooltip: 'Copy',
              icon: const Icon(Icons.copy),
              onPressed: () => copyText(context, _text),
            ),
          if (item.kind == ItemKind.link)
            IconButton(
              tooltip: 'Open link',
              icon: const Icon(Icons.open_in_new),
              onPressed: () => openLink(context, _text),
            ),
        ],
      ),
      Column(
        children: [
          if (removed)
            MaterialBanner(
              content: const Text('This item was deleted.'),
              actions: [
                TextButton(
                  onPressed: widget.onClose,
                  child: const Text('Close'),
                ),
              ],
            ),
          Expanded(
            // One selection area, so a selection runs across the note's blocks.
            child: SelectionArea(
              contextMenuBuilder: (context, region) => _selectionMenu(
                region,
                typstMath:
                    item.kind != ItemKind.link && noteUsesTypstMath(item.text),
              ),
              child: CustomScrollView(
                slivers: [
                  const SliverToBoxAdapter(child: SizedBox(height: 8)),
                  if (item.text.isNotEmpty)
                    SliverPadding(
                      padding: widget.textPadding,
                      sliver: _textBody(item),
                    ),
                  SliverPadding(
                    // The tiles have the usual padding themselves.
                    padding: EdgeInsets.symmetric(
                      horizontal: max(0, widget.textPadding.left - 16),
                    ),
                    sliver: SliverList.builder(
                      itemCount: item.attachments.length,
                      itemBuilder: (context, i) => SelectionContainer.disabled(
                        child: AttachmentTile(
                          item: item,
                          index: i,
                          locations: _locations,
                        ),
                      ),
                    ),
                  ),
                  const SliverToBoxAdapter(child: SizedBox(height: 8)),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// Whether the item is synced, its age, size and time left.
  Widget _status(BuildContext context, ItemView item) {
    final service = context.read<ItemsModel>();
    final totalBytes = item.attachments.fold(0, (sum, a) => sum + a.sizeBytes);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        ValueListenableBuilder(
          valueListenable: service.transferProgress(item.id),
          builder: (context, progress, _) => ItemStatusChip(
            item: item,
            progress: progress,
            onRetry: item.synced ? null : () => service.retrySyncItem(item.id),
            quiet: widget.quietStatus,
          ),
        ),
        const SizedBox(width: 8),
        Tooltip(
          message: formatAbsolute(
            DateTime.fromMillisecondsSinceEpoch(item.createdAtMs),
          ),
          child: Text(
            formatRelative(
              DateTime.fromMillisecondsSinceEpoch(item.createdAtMs),
            ),
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ),
        if (item.attachments.isNotEmpty) ...[
          const SizedBox(width: 8),
          Text(
            '· ${formatBytes(totalBytes)}',
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
        if (item.expiresAtMs != null) ...[
          const SizedBox(width: 8),
          BurnBadge(expiresAtMs: item.expiresAtMs!),
        ],
      ],
    );
  }

  /// The usual selection menu, plus "Copy as LaTeX" in a note with Typst math.
  static Widget _selectionMenu(
    SelectableRegionState region, {
    required bool typstMath,
  }) {
    final items = [...region.contextMenuButtonItems];
    final copy = items.indexWhere(
      (item) => item.type == ContextMenuButtonType.copy,
    );
    if (typstMath && copy != -1 && items[copy].onPressed != null) {
      final onCopy = items[copy].onPressed!;
      items.insert(
        copy + 1,
        ContextMenuButtonItem(
          label: 'Copy as LaTeX',
          onPressed: () => copyMathAsLatex(onCopy),
        ),
      );
    }
    return AdaptiveTextSelectionToolbar.buttonItems(
      anchors: region.contextMenuAnchors,
      buttonItems: items,
    );
  }

  Widget _textBody(ItemView item) {
    if (item.kind != ItemKind.link) {
      return NoteTextScale(child: NoteMarkdownSliver(data: item.text));
    }
    final uri = Uri.tryParse(item.text.trim());
    return SliverToBoxAdapter(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (uri != null)
            LinkPreviewCard(uri: uri, fallback: const SizedBox.shrink()),
          InkWell(
            onTap: () => openLink(context, _text),
            child: Text(
              item.text,
              style: TextStyle(
                color: Theme.of(context).colorScheme.primary,
                decoration: TextDecoration.underline,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Scales the text below it by the note size from [ThemeSettings], on top of
/// the system's text size. Formulas follow, as they size from it too.
class NoteTextScale extends StatelessWidget {
  final Widget child;

  const NoteTextScale({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    final scale = context.select<ThemeSettings, double>(
      (settings) => settings.noteTextScale,
    );
    if (scale == 1) return child;
    final media = MediaQuery.of(context);
    final system = media.textScaler.scale(100) / 100;
    return MediaQuery(
      data: media.copyWith(textScaler: TextScaler.linear(system * scale)),
      child: child,
    );
  }
}
