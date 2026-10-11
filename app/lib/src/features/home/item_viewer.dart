import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:provider/provider.dart';
import 'package:share_plus/share_plus.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:video_player/video_player.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/relative_time.dart';
import '../../rust/api.dart';
import 'item_status.dart';
import 'link_preview_card.dart';
import 'note_markdown.dart';

class ItemViewerPage extends StatefulWidget {
  final ItemView item;

  /// Ignored for anything that isn't a note.
  final bool startEditing;
  const ItemViewerPage({super.key, required this.item, this.startEditing = false});

  @override
  State<ItemViewerPage> createState() => _ItemViewerPageState();
}

class _ItemViewerPageState extends State<ItemViewerPage> {
  late final ItemKind _kind = widget.item.kind;
  Future<Uint8List?>? _imageBytes;
  Future<String?>? _filePath;
  VideoPlayerController? _videoController;

  TextEditingController? _editController;

  /// Compared on save to detect a concurrent edit from another device.
  String _editBase = '';
  bool _saving = false;

  bool get _editing => _editController != null;
  bool get _dirty => _editing && _editController!.text != _editBase;

  /// `widget.item` goes stale on edits; falls back to it once removed.
  ItemView get _item => context.read<StashService>().itemById(widget.item.id) ?? widget.item;

  late final StashService _service = context.read<StashService>();

  bool get _removed => context.read<StashService>().itemById(widget.item.id) == null;

  @override
  void initState() {
    super.initState();
    if (widget.startEditing && _kind == ItemKind.text) _startEditing();
    final service = _service;
    switch (_kind) {
      case ItemKind.image:
        _imageBytes = service.attachmentBytes(widget.item.id);
        _filePath = service.attachmentTempFilePath(widget.item);
      case ItemKind.video:
        _filePath = service.attachmentTempFilePath(widget.item).then((path) async {
          if (path == null || !mounted) return path;
          final controller = VideoPlayerController.file(File(path));
          await controller.initialize();
          if (!mounted) {
            unawaited(controller.dispose());
            return path;
          }
          setState(() => _videoController = controller);
          return path;
        });
      case ItemKind.pdf:
      case ItemKind.file:
        _filePath = service.attachmentTempFilePath(widget.item);
      case ItemKind.text:
      case ItemKind.link:
        break;
    }
  }

  @override
  void dispose() {
    // The player must let go of the file first, or Windows can't delete it.
    final closed = _videoController?.dispose() ?? Future<void>.value();
    _filePath?.then((path) async {
      await closed;
      if (path != null) _service.releaseAttachmentTempFile(path);
    }, onError: (_) {});
    _editController?.dispose();
    super.dispose();
  }

  String get _text => utf8.decode(_item.inlinePayload, allowMalformed: true);

  void _startEditing() {
    _editBase = _text;
    _editController = TextEditingController(text: _editBase)..addListener(() => setState(() {}));
  }

  void _stopEditing() {
    final controller = _editController;
    setState(() => _editController = null);
    // Disposed after the frame, once the TextField using it is gone.
    WidgetsBinding.instance.addPostFrameCallback((_) => controller?.dispose());
  }

  Future<bool> _confirm(String title, String content, String confirmLabel) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(title),
        content: Text(content),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: Text(confirmLabel)),
        ],
      ),
    );
    return confirmed == true;
  }

  Future<void> _cancelEditing() async {
    if (_dirty && !await _confirm('Discard changes?', 'Your edits to this note will be lost.', 'Discard')) return;
    if (mounted) _stopEditing();
  }

  Future<void> _saveEdit() async {
    final text = _editController!.text;
    if (!_dirty) {
      _stopEditing();
      return;
    }
    // Saving is last-write-wins on the whole note.
    if (!_removed &&
        _text != _editBase &&
        !await _confirm(
          'Note changed elsewhere',
          'This note was edited on another device while you were editing. Saving replaces that version with yours.',
          'Overwrite',
        )) {
      return;
    }
    if (!mounted) return;
    setState(() => _saving = true);
    try {
      final saved = await context.read<StashService>().editTextItem(widget.item.id, text);
      if (!mounted) return;
      if (saved) {
        _stopEditing();
      } else {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('This note was deleted, so your changes could not be saved')));
      }
    } on ApiError catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e.message)));
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  String _errorMessage(Object? error) => error == null ? 'Unavailable' : 'Unavailable: ${describeError(error)}';

  Future<void> _copy() async {
    await Clipboard.setData(ClipboardData(text: _text));
    if (mounted) ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied')));
  }

  Future<void> _openLink() async {
    final uri = Uri.tryParse(_text);
    if (uri == null || !await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Could not open link')));
    }
  }

  // Mobile has no user-visible filesystem to save into; the share sheet is the save action there.
  bool get _useShareSheet => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

  Future<void> _save() async {
    try {
      if (_useShareSheet) {
        final path = await _filePath;
        if (path == null) {
          if (mounted) {
            ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Attachment unavailable')));
          }
          return;
        }
        await SharePlus.instance.share(ShareParams(files: [XFile(path)], fileNameOverrides: [widget.item.contentType]));
        return;
      }
      final bytes = await context.read<StashService>().attachmentBytes(widget.item.id);
      if (bytes == null) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Attachment unavailable')));
        }
        return;
      }
      final saved = await FilePicker.saveFile(fileName: widget.item.contentType, bytes: bytes);
      if (saved != null && mounted) {
        final path = saved.toFilePath();
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text('Saved to $path', overflow: TextOverflow.ellipsis),
            duration: const Duration(seconds: 6),
            action: SnackBarAction(
              label: 'Copy path',
              onPressed: () => Clipboard.setData(ClipboardData(text: path)),
            ),
          ),
        );
      }
    } on ApiError catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<StashService>();
    final item = _item;
    final removed = _removed;
    return PopScope(
      canPop: !_dirty,
      onPopInvokedWithResult: (didPop, _) async {
        if (didPop) return;
        if (await _confirm('Discard changes?', 'Your edits to this note will be lost.', 'Discard') && context.mounted) {
          _stopEditing();
          Navigator.of(context).pop();
        }
      },
      child: _editing
          ? _editorScaffold(context, item)
          : _viewerScaffold(context, service, item, removed),
    );
  }

  Widget _editorScaffold(BuildContext context, ItemView item) {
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
        appBar: AppBar(
          leading: IconButton(
            tooltip: 'Cancel',
            icon: const Icon(Icons.close),
            onPressed: _saving ? null : _cancelEditing,
          ),
          title: const Text('Edit note'),
          actions: [
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: _saving
                  ? const Padding(
                      padding: EdgeInsets.all(12),
                      child: SizedBox.square(dimension: 20, child: CircularProgressIndicator(strokeWidth: 2)),
                    )
                  : TextButton(onPressed: _dirty ? _saveEdit : null, child: const Text('Save')),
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
            decoration: const InputDecoration.collapsed(hintText: 'Write a note'),
          ),
        ),
      ),
    );
  }

  Widget _viewerScaffold(
    BuildContext context,
    StashService service,
    ItemView item,
    bool removed,
  ) {
    return Scaffold(
      appBar: AppBar(
        title: Text(switch (_kind) {
          ItemKind.text => 'Note',
          ItemKind.link => 'Link',
          ItemKind.image => 'Image',
          ItemKind.video => 'Video',
          ItemKind.pdf => item.contentType,
          ItemKind.file => item.contentType,
        }),
        actions: [
          if (_kind == ItemKind.text && !removed)
            IconButton(
              tooltip: 'Edit',
              icon: const Icon(Icons.edit_outlined),
              onPressed: () => setState(_startEditing),
            ),
          if (_kind == ItemKind.text || _kind == ItemKind.link)
            IconButton(tooltip: 'Copy', icon: const Icon(Icons.copy), onPressed: _copy),
          if (_kind == ItemKind.link)
            IconButton(tooltip: 'Open', icon: const Icon(Icons.open_in_new), onPressed: _openLink),
          if (_kind == ItemKind.image || _kind == ItemKind.video || _kind == ItemKind.pdf || _kind == ItemKind.file)
            IconButton(tooltip: 'Save', icon: const Icon(Icons.ios_share), onPressed: _save),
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
                    onRetry: item.synced ? null : () => service.retrySyncItem(item.id),
                  ),
                ),
                const SizedBox(width: 8),
                Tooltip(
                  message: formatAbsolute(DateTime.fromMillisecondsSinceEpoch(item.createdAtMs.toInt())),
                  child: Text(
                    formatRelative(DateTime.fromMillisecondsSinceEpoch(item.createdAtMs.toInt())),
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ),
                if (item.attachmentSizeBytes != null) ...[
                  const SizedBox(width: 8),
                  Text(
                    '· ${formatBytes(item.attachmentSizeBytes!.toInt())}',
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ],
              ],
            ),
          ),
          const Divider(height: 1),
          if (removed)
            MaterialBanner(
              content: const Text('This item was deleted.'),
              actions: [TextButton(onPressed: () => Navigator.of(context).maybePop(), child: const Text('Close'))],
            ),
          Expanded(child: _body(context, item)),
        ],
      ),
    );
  }

  Widget _body(BuildContext context, ItemView item) {
    switch (_kind) {
      case ItemKind.text:
        return SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: NoteMarkdown(data: _text),
        );
      case ItemKind.link:
        final uri = Uri.tryParse(_text);
        return SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              if (uri != null) LinkPreviewCard(uri: uri, fallback: const SizedBox.shrink()),
              InkWell(
                onTap: _openLink,
                child: Text(
                  _text,
                  style: const TextStyle(color: Colors.blue, decoration: TextDecoration.underline),
                ),
              ),
            ],
          ),
        );
      case ItemKind.image:
        return FutureBuilder<Uint8List?>(
          future: _imageBytes,
          builder: (context, snapshot) {
            if (snapshot.connectionState != ConnectionState.done) {
              return const Center(child: CircularProgressIndicator());
            }
            if (snapshot.hasError) return Center(child: Text(_errorMessage(snapshot.error)));
            final bytes = snapshot.data;
            if (bytes == null) return const Center(child: Text('Image unavailable'));
            return InteractiveViewer(child: Center(child: Image.memory(bytes)));
          },
        );
      case ItemKind.video:
        return FutureBuilder<String?>(
          future: _filePath,
          builder: (context, snapshot) {
            final controller = _videoController;
            if (controller == null || !controller.value.isInitialized) {
              if (snapshot.connectionState == ConnectionState.done) {
                if (snapshot.hasError) return Center(child: Text(_errorMessage(snapshot.error)));
                if (snapshot.data == null) return const Center(child: Text('Video unavailable'));
              }
              return const Center(child: CircularProgressIndicator());
            }
            return Center(
              child: AspectRatio(
                aspectRatio: controller.value.aspectRatio,
                child: GestureDetector(
                  onTap: () => setState(() {
                    controller.value.isPlaying ? controller.pause() : controller.play();
                  }),
                  child: Stack(
                    alignment: Alignment.center,
                    children: [
                      VideoPlayer(controller),
                      if (!controller.value.isPlaying)
                        const Icon(Icons.play_circle, size: 64, color: Colors.white70),
                    ],
                  ),
                ),
              ),
            );
          },
        );
      case ItemKind.pdf:
        return FutureBuilder<String?>(
          future: _filePath,
          builder: (context, snapshot) {
            if (snapshot.connectionState != ConnectionState.done) {
              return const Center(child: CircularProgressIndicator());
            }
            if (snapshot.hasError) return Center(child: Text(_errorMessage(snapshot.error)));
            final path = snapshot.data;
            if (path == null) return const Center(child: Text('PDF unavailable'));
            return PdfViewer.file(
              path,
              params: PdfViewerParams(
                errorBannerBuilder: (context, error, stackTrace, documentRef) =>
                    Center(child: Text("Couldn't open this PDF: ${describeError(error)}")),
              ),
            );
          },
        );
      case ItemKind.file:
        return Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.insert_drive_file, size: 64),
                const SizedBox(height: 16),
                Text(item.contentType, textAlign: TextAlign.center),
                const SizedBox(height: 24),
                FilledButton.icon(
                  onPressed: _save,
                  icon: const Icon(Icons.ios_share),
                  label: const Text('Save'),
                ),
              ],
            ),
          ),
        );
    }
  }
}
