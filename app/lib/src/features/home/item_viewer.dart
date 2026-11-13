import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import 'attachment_thumbnail.dart';
import 'attachment_viewer.dart';
import 'burn_badge.dart';
import 'item_status.dart';
import 'link_preview_card.dart';
import 'note_markdown.dart';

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
  TextEditingController? _editController;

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
    _editController = TextEditingController(text: _editBase)
      ..addListener(() => setState(() {}));
  }

  void _stopEditing() {
    final controller = _editController;
    setState(() => _editController = null);
    // Disposed after the frame, once the TextField using it is gone.
    WidgetsBinding.instance.addPostFrameCallback((_) => controller?.dispose());
  }

  Future<bool> _confirm(
    String title,
    String content,
    String confirmLabel,
  ) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(title),
        content: Text(content),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(context, true),
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
    return confirmed == true;
  }

  Future<void> _cancelEditing() async {
    if (_dirty &&
        !await _confirm(
          'Discard changes?',
          'Your edits will be lost.',
          'Discard',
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
        !await _confirm(
          'Changed elsewhere',
          'This text was edited on another device while you were editing. Saving replaces that version with yours.',
          'Overwrite',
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
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text(
              'This item was deleted, so your changes could not be saved',
            ),
          ),
        );
      }
    } on ApiError catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(e.message)));
      }
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _copy() async {
    await Clipboard.setData(ClipboardData(text: _text));
    if (mounted) {
      ScaffoldMessenger.of(context)
          .showSnackBar(const SnackBar(content: Text('Copied')));
    }
  }

  Future<void> _openLink() async {
    final uri = Uri.tryParse(_text.trim());
    if (uri == null ||
        !await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('Could not open link')));
      }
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
        if (await _confirm(
              'Discard changes?',
              'Your edits will be lost.',
              'Discard',
            ) &&
            context.mounted) {
          _stopEditing();
          Navigator.of(context).pop();
        }
      },
      child: _editing
          ? _editorScaffold(item)
          : _viewerScaffold(context, service, item, _removed),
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
          child: TextField(
            controller: _editController,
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
    );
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
              onPressed: _copy,
            ),
          if (item.kind == ItemKind.link)
            IconButton(
              tooltip: 'Open',
              icon: const Icon(Icons.open_in_new),
              onPressed: _openLink,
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
                  itemBuilder: (context, i) => _AttachmentTile(
                    item: item,
                    attachment: item.attachments[i],
                    locations: _locations,
                  ),
                ),
                const SliverToBoxAdapter(child: SizedBox(height: 8)),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _textBody(ItemView item) {
    if (item.kind != ItemKind.link) return NoteMarkdownSliver(data: item.text);
    final uri = Uri.tryParse(item.text.trim());
    return SliverToBoxAdapter(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (uri != null)
            LinkPreviewCard(uri: uri, fallback: const SizedBox.shrink()),
          InkWell(
            onTap: _openLink,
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

class _AttachmentTile extends StatelessWidget {
  final ItemView item;
  final AttachmentView attachment;

  final Future<Map<String, AttachmentLocation>>? locations;

  const _AttachmentTile({
    required this.item,
    required this.attachment,
    required this.locations,
  });

  /// Null while it isn't known.
  static String? _locationLabel(AttachmentLocation? location) =>
      switch (location) {
        AttachmentLocation.thisDevice => 'On this device',
        AttachmentLocation.relay => 'On the relay',
        AttachmentLocation.otherDevice => 'Only on another device',
        AttachmentLocation.unknown || null => null,
      };

  @override
  Widget build(BuildContext context) {
    return ListTile(
      leading: SizedBox.square(
        dimension: 48,
        child: hasThumbnail(attachment)
            ? AttachmentThumbnail(itemId: item.id, attachment: attachment)
            : Icon(kindIcon(attachment.kind)),
      ),
      title: Text(attachment.name, overflow: TextOverflow.ellipsis),
      subtitle: FutureBuilder(
        future: locations,
        builder: (context, snapshot) {
          final where = _locationLabel(snapshot.data?[attachment.blobId]);
          final size = formatBytes(attachment.sizeBytes);
          return Text(where == null ? size : '$size · $where');
        },
      ),
      trailing: IconButton(
        tooltip: 'Save',
        icon: Icon(saveIcon),
        onPressed: () => saveAttachment(context, item.id, attachment),
      ),
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute(
          builder: (_) =>
              AttachmentViewerPage(itemId: item.id, attachment: attachment),
        ),
      ),
    );
  }
}
