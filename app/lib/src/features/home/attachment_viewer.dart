import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:provider/provider.dart';
import 'package:share_plus/share_plus.dart';
import 'package:video_player/video_player.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../../core/utils/format_bytes.dart';
import '../../core/utils/audio_wave.dart';
import '../../core/utils/svg.dart';
import 'audio_wave_view.dart';

/// Mobile has no user-visible filesystem to save into; the share sheet is the save action there.
bool get _useShareSheet => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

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
  void unavailable() => messenger.showSnackBar(
    const SnackBar(content: Text('Attachment unavailable')),
  );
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
        messenger.showSnackBar(
          SnackBar(content: Text("Couldn't save: ${e.message}")),
        );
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
    messenger.showSnackBar(SnackBar(content: Text(e.message)));
  }
}

/// One attachment, full screen.
class AttachmentViewerPage extends StatefulWidget {
  final String itemId;
  final AttachmentView attachment;

  const AttachmentViewerPage({
    super.key,
    required this.itemId,
    required this.attachment,
  });

  @override
  State<AttachmentViewerPage> createState() => _AttachmentViewerPageState();
}

class _AttachmentViewerPageState extends State<AttachmentViewerPage> {
  late final ItemsModel _model = context.read<ItemsModel>();
  AttachmentView get _attachment => widget.attachment;

  Future<Uint8List?>? _imageBytes;
  Future<String?>? _filePath;
  VideoPlayerController? _videoController;
  Future<AudioWave?>? _wave;

  @override
  void initState() {
    super.initState();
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
        break;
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
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(
        title: Row(
          children: [
            Flexible(
              child: Text(_attachment.name, overflow: TextOverflow.ellipsis),
            ),
            const SizedBox(width: 8),
            Text(
              formatBytes(_attachment.sizeBytes),
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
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
      body: Column(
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
          Expanded(child: _body(context)),
        ],
      ),
    );
  }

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
        return Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(Icons.insert_drive_file, size: 64),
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
}
