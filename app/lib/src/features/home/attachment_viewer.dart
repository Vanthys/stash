import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:provider/provider.dart';
import 'package:share_plus/share_plus.dart';
import 'package:video_player/video_player.dart';

import '../../core/ui/fonts.dart';
import '../../core/ui/platform.dart';
import '../../core/ui/snack.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/audio_wave.dart';
import '../../core/utils/svg.dart';
import '../../core/utils/text_attachment.dart';
import 'audio_wave_view.dart';
import 'note_markdown.dart';
import 'viewer_frame.dart';

/// Mobile has no user-visible filesystem to save into; the share sheet is the save action there.
bool get _useShareSheet => hostIsMobile;

/// Matches what `saveAttachment` does: share on mobile, write a file elsewhere.
IconData get saveIcon => _useShareSheet ? Icons.ios_share : Icons.save_alt;

/// Saves an attachment: the share sheet on mobile, a save dialog elsewhere.
Future<void> saveAttachment(
  BuildContext context,
  String itemId,
  AttachmentView attachment,
) async {
  final model = context.read<ItemsModel>();
  final messenger = ScaffoldMessenger.of(context);
  void unavailable() => messenger.showMessage('Attachment unavailable');
  try {
    if (_useShareSheet) {
      final path = await model.attachmentTempFilePath(itemId, attachment);
      if (path == null) return unavailable();
      try {
        await SharePlus.instance.share(
          ShareParams(
            files: [XFile(path)],
            fileNameOverrides: [attachment.name],
          ),
        );
      } finally {
        model.releaseAttachmentTempFile(path);
      }
      return;
    }
    // Decrypted first, a chunk at a time, so a failed fetch never touches
    // the chosen file. The dialog then empties it, since it writes the bytes
    // it gets, and the copy replaces it once whole. Desktops return a plain
    // file.
    final temp = await model.attachmentTempFilePath(itemId, attachment);
    if (temp == null) return unavailable();
    try {
      final saved = await FilePicker.saveFile(
        fileName: attachment.name,
        bytes: Uint8List(0),
      );
      if (saved == null) return;
      if (saved.scheme != 'file') return unavailable();
      final path = saved.toFilePath();
      final partial = '$path.${DateTime.now().microsecondsSinceEpoch}.part';
      try {
        await File(temp).copy(partial);
        await File(partial).rename(path);
      } on FileSystemException catch (e) {
        try {
          await File(partial).delete();
        } on FileSystemException {
          // Never created.
        }
        messenger.showMessage("Couldn't save: ${e.message}");
        return;
      }
      messenger.showSnackBar(
        SnackBar(
          content: Text('Saved to $path', overflow: TextOverflow.ellipsis),
          duration: const Duration(seconds: 6),
          // A snackbar with an action stays until dismissed, unless told otherwise.
          persist: false,
          action: SnackBarAction(
            label: 'Copy path',
            onPressed: () => Clipboard.setData(ClipboardData(text: path)),
          ),
        ),
      );
    } finally {
      model.releaseAttachmentTempFile(temp);
    }
  } on ApiError catch (e) {
    messenger.showMessage(e.message);
  }
}

/// An item's attachments in a page of their own.
class AttachmentViewerPage extends StatelessWidget {
  final String itemId;
  final List<AttachmentView> attachments;
  final int initialIndex;

  const AttachmentViewerPage({
    super.key,
    required this.itemId,
    required this.attachments,
    this.initialIndex = 0,
  });

  @override
  Widget build(BuildContext context) => AttachmentViewer(
    itemId: itemId,
    attachments: attachments,
    initialIndex: initialIndex,
    frame: viewerPageFrame,
  );
}

/// An item's attachments, in any [frame], one at a time: swipe, the arrow keys
/// or the side buttons move between them.
class AttachmentViewer extends StatefulWidget {
  final String itemId;
  final List<AttachmentView> attachments;
  final int initialIndex;
  final ViewerFrame frame;

  const AttachmentViewer({
    super.key,
    required this.itemId,
    required this.attachments,
    this.initialIndex = 0,
    required this.frame,
  });

  @override
  State<AttachmentViewer> createState() => _AttachmentViewerState();
}

class _AttachmentViewerState extends State<AttachmentViewer> {
  late final ItemsModel _model = context.read<ItemsModel>();
  late final _pages = PageController(initialPage: widget.initialIndex);
  late int _index = widget.initialIndex;

  /// A zoomed picture takes drags to pan instead of to swipe.
  bool _zoomed = false;

  List<AttachmentView> get _attachments => widget.attachments;
  AttachmentView get _attachment => _attachments[_index];

  /// Takes focus back from a page left behind, so keys reach the gallery
  /// and not the controls of an attachment that's off screen.
  final _focus = FocusNode(debugLabel: 'attachment gallery');

  @override
  void dispose() {
    _pages.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _go(int index) {
    if (index < 0 || index >= _attachments.length) return;
    _pages.animateToPage(
      index,
      duration: const Duration(milliseconds: 250),
      curve: Curves.easeOut,
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final count = _attachments.length;
    final muted = theme.textTheme.bodySmall?.copyWith(
      color: theme.colorScheme.onSurfaceVariant,
    );
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowLeft): () =>
            _go(_index - 1),
        const SingleActivator(LogicalKeyboardKey.arrowRight): () =>
            _go(_index + 1),
      },
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: widget.frame(
          context,
          ViewerBar(
            title: Row(
              children: [
                Flexible(
                  child: Text(
                    _attachment.name,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                const SizedBox(width: 8),
                Text(formatBytes(_attachment.sizeBytes), style: muted),
                if (count > 1) ...[
                  const SizedBox(width: 8),
                  Text(
                    '${_index + 1} / $count',
                    key: const ValueKey('position'),
                    style: muted,
                  ),
                ],
              ],
            ),
            actions: [
              IconButton(
                tooltip: 'Save',
                icon: Icon(saveIcon),
                onPressed: () =>
                    saveAttachment(context, widget.itemId, _attachment),
              ),
            ],
          ),
          Column(
            children: [
              ValueListenableBuilder(
                valueListenable: _model.transferProgress(widget.itemId),
                builder: (context, progress, _) => progress == null
                    ? const SizedBox.shrink()
                    : LinearProgressIndicator(
                        minHeight: 3,
                        value: progress.fraction,
                      ),
              ),
              Expanded(
                child: Stack(
                  children: [
                    PageView.builder(
                      controller: _pages,
                      // Builds the neighbours too, so they're loaded on arrival.
                      allowImplicitScrolling: true,
                      physics: _zoomed
                          ? const NeverScrollableScrollPhysics()
                          : null,
                      itemCount: count,
                      onPageChanged: (index) {
                        setState(() {
                          _index = index;
                          _zoomed = false;
                        });
                        _focus.requestFocus();
                      },
                      // Only the page on screen can hold focus, so Space
                      // can't restart a player that was swiped away.
                      itemBuilder: (context, index) => ExcludeFocus(
                        excluding: index != _index,
                        child: _AttachmentPage(
                          key: ValueKey(index),
                          itemId: widget.itemId,
                          attachment: _attachments[index],
                          active: index == _index,
                          onZoomed: (zoomed) {
                            if (index == _index && zoomed != _zoomed) {
                              setState(() => _zoomed = zoomed);
                            }
                          },
                          onStep: (step) => _go(_index + step),
                        ),
                      ),
                    ),
                    if (isDesktop && count > 1) ...[
                      _SideButton(
                        alignment: Alignment.centerLeft,
                        icon: Icons.chevron_left,
                        tooltip: 'Previous',
                        onPressed: _index > 0 ? () => _go(_index - 1) : null,
                      ),
                      _SideButton(
                        alignment: Alignment.centerRight,
                        icon: Icons.chevron_right,
                        tooltip: 'Next',
                        onPressed: _index < count - 1
                            ? () => _go(_index + 1)
                            : null,
                      ),
                    ],
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SideButton extends StatelessWidget {
  final Alignment alignment;
  final IconData icon;
  final String tooltip;
  final VoidCallback? onPressed;

  const _SideButton({
    required this.alignment,
    required this.icon,
    required this.tooltip,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    if (onPressed == null) return const SizedBox.shrink();
    return Align(
      alignment: alignment,
      child: Padding(
        padding: const EdgeInsets.all(8),
        child: IconButton.filledTonal(
          tooltip: tooltip,
          icon: Icon(icon),
          onPressed: onPressed,
        ),
      ),
    );
  }
}

/// One attachment in the viewer. Built a page ahead, so a player pauses
/// while its page isn't [active].
class _AttachmentPage extends StatefulWidget {
  final String itemId;
  final AttachmentView attachment;
  final bool active;
  final ValueChanged<bool> onZoomed;

  /// Moves the gallery by one: -1 back, 1 forward. For a viewer that keeps
  /// the arrow keys for itself.
  final ValueChanged<int> onStep;

  const _AttachmentPage({
    super.key,
    required this.itemId,
    required this.attachment,
    required this.active,
    required this.onZoomed,
    required this.onStep,
  });

  @override
  State<_AttachmentPage> createState() => _AttachmentPageState();
}

class _AttachmentPageState extends State<_AttachmentPage> {
  late final ItemsModel _model = context.read<ItemsModel>();
  AttachmentView get _attachment => widget.attachment;

  Future<Uint8List?>? _imageBytes;
  Future<String?>? _filePath;
  VideoPlayerController? _videoController;
  Future<AudioWave?>? _wave;
  Future<({String text, bool cut})?>? _text;
  final _zoom = TransformationController();

  @override
  void initState() {
    super.initState();
    _zoom.addListener(
      () => widget.onZoomed(_zoom.value.getMaxScaleOnAxis() > 1.01),
    );
    switch (_attachment.kind) {
      case ItemKind.image:
        _imageBytes = _model.attachmentBytes(widget.itemId, _attachment);
      case ItemKind.audio:
        // Cached by its card, so the waveform shows right away.
        _wave = _model
            .thumbnail(widget.itemId, _attachment)
            .then((bytes) => bytes == null ? null : AudioWave.decode(bytes))
            .catchError((Object _) => null);
        _openPlayer();
      case ItemKind.video:
        _openPlayer();
      case ItemKind.pdf:
        _filePath = _model.attachmentTempFilePath(widget.itemId, _attachment);
      case ItemKind.file:
      case ItemKind.text:
      case ItemKind.link:
        if (_isText) _openText();
    }
  }

  bool get _isText => isTextAttachment(_attachment.mimeType, _attachment.name);

  /// Read from the temp file, so a large one is never loaded whole.
  void _openText() {
    final path = _model.attachmentTempFilePath(widget.itemId, _attachment);
    _filePath = path;
    _text = path.then((path) => path == null ? null : readTextPreview(path));
  }

  @override
  void didUpdateWidget(_AttachmentPage old) {
    super.didUpdateWidget(old);
    if (old.active && !widget.active) {
      _videoController?.pause();
      _zoom.value = Matrix4.identity();
    }
  }

  /// Video and audio both play through video_player.
  void _openPlayer() {
    _filePath = _model.attachmentTempFilePath(widget.itemId, _attachment).then((
      path,
    ) async {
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
  }

  @override
  void dispose() {
    _zoom.dispose();
    // The player must let go of the file first, or Windows can't delete it.
    final closed = _videoController?.dispose() ?? Future<void>.value();
    _filePath?.then((path) async {
      await closed;
      if (path != null) _model.releaseAttachmentTempFile(path);
    }, onError: (_) {});
    super.dispose();
  }

  String _errorMessage(Object? error) =>
      error == null ? 'Unavailable' : 'Unavailable: ${describeError(error)}';

  @override
  Widget build(BuildContext context) => _body(context);

  Widget _body(BuildContext context) {
    switch (_attachment.kind) {
      case ItemKind.audio:
        return FutureBuilder<String?>(
          future: _filePath,
          builder: (context, snapshot) {
            final controller = _videoController;
            if (controller == null || !controller.value.isInitialized) {
              if (snapshot.connectionState == ConnectionState.done) {
                if (snapshot.hasError) {
                  return Center(child: Text(_errorMessage(snapshot.error)));
                }
                if (snapshot.data == null) {
                  return const Center(child: Text('Audio unavailable'));
                }
              }
              return const Center(child: CircularProgressIndicator());
            }
            return FutureBuilder<AudioWave?>(
              future: _wave,
              builder: (context, wave) =>
                  AudioPlayerView(controller: controller, wave: wave.data),
            );
          },
        );
      case ItemKind.image:
        return FutureBuilder<Uint8List?>(
          future: _imageBytes,
          builder: (context, snapshot) {
            if (snapshot.connectionState != ConnectionState.done) {
              return const Center(child: CircularProgressIndicator());
            }
            if (snapshot.hasError) {
              return Center(child: Text(_errorMessage(snapshot.error)));
            }
            final bytes = snapshot.data;
            if (bytes == null) {
              return const Center(child: Text('Image unavailable'));
            }
            Widget unreadable(BuildContext context, Object error, _) =>
                const Center(child: Text("This image can't be shown"));
            return InteractiveViewer(
              transformationController: _zoom,
              child: Center(
                child: isSvg(_attachment.mimeType)
                    ? SvgPicture.memory(bytes, errorBuilder: unreadable)
                    : Image.memory(bytes, errorBuilder: unreadable),
              ),
            );
          },
        );
      case ItemKind.video:
        return FutureBuilder<String?>(
          future: _filePath,
          builder: (context, snapshot) {
            final controller = _videoController;
            if (controller == null || !controller.value.isInitialized) {
              if (snapshot.connectionState == ConnectionState.done) {
                if (snapshot.hasError) {
                  return Center(child: Text(_errorMessage(snapshot.error)));
                }
                if (snapshot.data == null) {
                  return const Center(child: Text('Video unavailable'));
                }
              }
              return const Center(child: CircularProgressIndicator());
            }
            return Center(
              child: AspectRatio(
                aspectRatio: controller.value.aspectRatio,
                child: GestureDetector(
                  onTap: () => setState(() {
                    controller.value.isPlaying
                        ? controller.pause()
                        : controller.play();
                  }),
                  child: Stack(
                    alignment: Alignment.center,
                    children: [
                      VideoPlayer(controller),
                      if (!controller.value.isPlaying)
                        const Icon(
                          Icons.play_circle,
                          size: 64,
                          color: Colors.white70,
                        ),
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
            if (snapshot.hasError) {
              return Center(child: Text(_errorMessage(snapshot.error)));
            }
            final path = snapshot.data;
            if (path == null) {
              return const Center(child: Text('PDF unavailable'));
            }
            return PdfViewer.file(
              path,
              params: PdfViewerParams(
                // Left and right move the gallery; the PDF keeps the rest.
                onKey: (params, key, isRealKeyPress) {
                  final step = switch (key) {
                    LogicalKeyboardKey.arrowLeft => -1,
                    LogicalKeyboardKey.arrowRight => 1,
                    _ => 0,
                  };
                  if (step == 0) return null;
                  if (isRealKeyPress) widget.onStep(step);
                  return true;
                },
                errorBannerBuilder: (context, error, stackTrace, documentRef) =>
                    Center(
                      child: Text(
                        "Couldn't open this PDF: ${describeError(error)}",
                      ),
                    ),
              ),
            );
          },
        );
      case ItemKind.file:
      case ItemKind.text:
      case ItemKind.link:
        if (_isText) return _textBody(context);
        return Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.insert_drive_file_outlined, size: 64),
                const SizedBox(height: 16),
                Text(_attachment.name, textAlign: TextAlign.center),
                const SizedBox(height: 24),
                FilledButton.icon(
                  onPressed: () =>
                      saveAttachment(context, widget.itemId, _attachment),
                  icon: Icon(saveIcon),
                  label: const Text('Save'),
                ),
              ],
            ),
          ),
        );
    }
  }

  Widget _textBody(BuildContext context) {
    return FutureBuilder(
      future: _text,
      builder: (context, snapshot) {
        if (snapshot.connectionState != ConnectionState.done) {
          return const Center(child: CircularProgressIndicator());
        }
        if (snapshot.hasError) {
          return Center(child: Text(_errorMessage(snapshot.error)));
        }
        final preview = snapshot.data;
        if (preview == null) {
          return const Center(child: Text('File unavailable'));
        }
        final theme = Theme.of(context);
        return SelectionArea(
          child: CustomScrollView(
            slivers: [
              SliverPadding(
                // Clear of the side buttons.
                padding: EdgeInsets.fromLTRB(
                  isDesktop ? 56 : 16,
                  16,
                  isDesktop ? 56 : 16,
                  0,
                ),
                sliver:
                    isMarkdownAttachment(_attachment.mimeType, _attachment.name)
                    ? NoteMarkdownSliver(data: preview.text)
                    : SliverToBoxAdapter(
                        child: Text(
                          preview.text,
                          style: theme.textTheme.bodyMedium?.copyWith(
                            fontFamily: monoFont,
                          ),
                        ),
                      ),
              ),
              SliverPadding(
                padding: EdgeInsets.symmetric(
                  horizontal: isDesktop ? 56 : 16,
                  vertical: 16,
                ),
                sliver: SliverToBoxAdapter(
                  child: preview.cut
                      ? Text(
                          'Showing the first ${formatBytes(textPreviewLimit)} '
                          'of ${formatBytes(_attachment.sizeBytes)}. Save it '
                          'to see the rest.',
                          style: theme.textTheme.bodySmall,
                        )
                      : null,
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}
