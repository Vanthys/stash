import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../core/ui/actions.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/snack.dart';
import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/services/theme_settings.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'attachment_tile.dart';
import 'burn_badge.dart';
import 'item_status.dart';
import 'link_preview_card.dart';
import 'math_selection.dart';
import 'note_markdown.dart';
import 'note_source.dart';
import 'note_syntax.dart';

/// An item's text and attachments. The text is editable; attachments are fixed once sent.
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
  NoteSourceController? _editController;

  /// Compared on save to detect a concurrent edit from another device.
  String _editBase = '';
  bool _saving = false;

  /// Where the attachments of [_locatedItem] are, by blob id.
  Future<Map<String, AttachmentLocation>>? _locations;
  ItemView? _locatedItem;

  bool get _editing => _editController != null;
  bool get _dirty => _editing && _editController!.text != _editBase;

  /// `widget.item` goes stale on edits; falls back to it once removed.
  ItemView get _item =>
      context.read<ItemsModel>().itemById(widget.item.id) ?? widget.item;

  bool get _removed =>
      context.read<ItemsModel>().itemById(widget.item.id) == null;

  @override
  void initState() {
    super.initState();
    if (widget.startEditing) _startEditing();
  }

  @override
  void dispose() {
    _editController?.dispose();
    super.dispose();
  }

  String get _text => _item.text;

  void _startEditing() {
    _editBase = _text;
    _editController = NoteSourceController(text: _editBase)
      ..addListener(() => setState(() {}));
  }

  void _stopEditing() {
    final controller = _editController;
    setState(() => _editController = null);
    // Disposed after the frame, once the TextField using it is gone.
    WidgetsBinding.instance.addPostFrameCallback((_) => controller?.dispose());
  }

  Future<void> _cancelEditing() async {
    if (_dirty &&
        !await confirm(
          context,
          title: 'Discard changes?',
          content: 'Your edits will be lost.',
          confirmLabel: 'Discard',
        )) {
      return;
    }
    if (mounted) _stopEditing();
  }

  Future<void> _saveEdit() async {
    final text = _editController!.text;
    if (!_dirty) {
      _stopEditing();
      return;
    }
    // Saving is last-write-wins on the whole text.
    if (!_removed &&
        _text != _editBase &&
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
        _stopEditing();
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
    return PopScope(
      canPop: !_dirty,
      onPopInvokedWithResult: (didPop, _) async {
        if (didPop) return;
        if (await confirm(
              context,
              title: 'Discard changes?',
              content: 'Your edits will be lost.',
              confirmLabel: 'Discard',
            ) &&
            context.mounted) {
          _stopEditing();
          Navigator.of(context).pop();
        }
      },
      child: _editing
          ? _editorScaffold(item)
          : CallbackShortcuts(
              bindings: _zoomBindings(),
              child: Focus(
                autofocus: true,
                child: _viewerScaffold(context, service, item, _removed),
              ),
            ),
    );
  }

  Widget _editorScaffold(ItemView item) {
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
      child: Scaffold(
        appBar: StashAppBar(
          leading: IconButton(
            tooltip: 'Cancel',
            icon: const Icon(Icons.close),
            onPressed: _saving ? null : _cancelEditing,
          ),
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
                  : TextButton(
                      onPressed: _dirty ? _saveEdit : null,
                      child: const Text('Save'),
                    ),
            ),
          ],
        ),
        body: Padding(
          padding: const EdgeInsets.all(16),
          child: _NoteTextScale(
            child: NoteSourceField(
              controller: _editController!,
              child: TextField(
                controller: _editController,
                inputFormatters: const [ListContinuation(), PasteAsMarkdown()],
                autofocus: true,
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

  Widget _viewerScaffold(
    BuildContext context,
    ItemsModel service,
    ItemView item,
    bool removed,
  ) {
    final totalBytes = item.attachments.fold(0, (sum, a) => sum + a.sizeBytes);
    return Scaffold(
      appBar: StashAppBar(
        title: Text(_title(item), overflow: TextOverflow.ellipsis),
        actions: [
          if (!removed)
            IconButton(
              tooltip: item.attachments.isEmpty ? 'Edit' : 'Edit text',
              icon: const Icon(Icons.edit_outlined),
              onPressed: () => setState(_startEditing),
            ),
          if (item.text.isNotEmpty)
            IconButton(
              tooltip: 'Copy',
              icon: const Icon(Icons.copy),
              onPressed: () => copyText(context, _text),
            ),
          if (item.kind == ItemKind.link)
            IconButton(
              tooltip: 'Open',
              icon: const Icon(Icons.open_in_new),
              onPressed: () => openLink(context, _text),
            ),
        ],
      ),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            child: Row(
              children: [
                ValueListenableBuilder(
                  valueListenable: service.transferProgress(item.id),
                  builder: (context, progress, _) => ItemStatusChip(
                    item: item,
                    progress: progress,
                    onRetry: item.synced
                        ? null
                        : () => service.retrySyncItem(item.id),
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
            ),
          ),
          const Divider(height: 1),
          if (removed)
            MaterialBanner(
              content: const Text('This item was deleted.'),
              actions: [
                TextButton(
                  onPressed: () => Navigator.of(context).maybePop(),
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
                      padding: const EdgeInsets.all(16),
                      sliver: _textBody(item),
                    ),
                  SliverList.builder(
                    itemCount: item.attachments.length,
                    itemBuilder: (context, i) => SelectionContainer.disabled(
                      child: AttachmentTile(
                        item: item,
                        index: i,
                        locations: _locations,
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
      return _NoteTextScale(child: NoteMarkdownSliver(data: item.text));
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
class _NoteTextScale extends StatelessWidget {
  final Widget child;

  const _NoteTextScale({required this.child});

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
