import 'package:fc_native_video_thumbnail/fc_native_video_thumbnail.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:provider/provider.dart';

import '../../core/services/attachment_store.dart';
import '../../core/services/previews.dart';
import '../../core/services/stash_service.dart';
import '../../rust_api.dart';

IconData kindIcon(ItemKind kind) => switch (kind) {
  ItemKind.link => Icons.link,
  ItemKind.image => Icons.image_outlined,
  ItemKind.video => Icons.videocam_outlined,
  ItemKind.pdf => Icons.picture_as_pdf_outlined,
  ItemKind.file => Icons.attach_file,
  ItemKind.text => Icons.notes,
};

/// Whether this attachment gets a thumbnail at all.
bool hasThumbnail(AttachmentView attachment) => switch (attachment.kind) {
  ItemKind.image || ItemKind.pdf => true,
  ItemKind.video => !kIsWeb,
  _ => false,
};

/// An attachment's thumbnail, filling its box. Shows the ThumbHash preview
/// right away and fades to the real thumbnail once it's ready. Attachments
/// without a thumbnail show their icon and name.
class AttachmentThumbnail extends StatefulWidget {
  final Uint8List itemId;
  final AttachmentView attachment;

  const AttachmentThumbnail({
    super.key,
    required this.itemId,
    required this.attachment,
  });

  @override
  State<AttachmentThumbnail> createState() => _AttachmentThumbnailState();
}

class _AttachmentThumbnailState extends State<AttachmentThumbnail> {
  Future<Uint8List?>? _thumbnail;
  Future<Uint8List>? _preview;

  AttachmentView get _attachment => widget.attachment;

  @override
  void initState() {
    super.initState();
    final preview = _attachment.preview;
    if (preview != null) _preview = renderPreview(preview);
    if (!hasThumbnail(_attachment)) return;
    final model = context.read<ItemsModel>();
    // A card scrolled away before its turn drops its job.
    bool cancelled() => !mounted;
    _thumbnail = switch (_attachment.kind) {
      ItemKind.image => model.imageThumbnail(
        widget.itemId,
        _attachment,
        cancelled: cancelled,
      ),
      ItemKind.video => _loadQueued(
        model,
        () => _generateVideoThumbnail(model),
        cancelled,
      ),
      _ => _loadQueued(model, () => _generatePdfThumbnail(model), cancelled),
    };
  }

  Future<Uint8List?> _loadQueued(
    ItemsModel model,
    Future<Uint8List?> Function() generate,
    bool Function() cancelled,
  ) async {
    final cached = await model.cachedThumbnail(_attachment);
    if (cached != null) return cached;
    return model.runThumbnailJob<Uint8List?>(generate, cancelled: cancelled);
  }

  /// Null for a corrupt or password-protected PDF.
  Future<Uint8List?> _generatePdfThumbnail(ItemsModel model) async {
    final path = await model.attachmentTempFilePath(widget.itemId, _attachment);
    if (path == null) return null;
    PdfDocument? document;
    try {
      document = await PdfDocument.openFile(path);
      if (document.pages.isEmpty) return null;
      final page = document.pages.first;
      const width = 400.0;
      final rendered = await page.render(
        fullWidth: width,
        fullHeight: width * page.height / page.width,
        backgroundColor: 0xFFFFFFFF,
      );
      if (rendered == null) return null;
      final image = await rendered.createImage();
      rendered.dispose();
      final Uint8List bytes;
      try {
        bytes = await AttachmentStore.encodeThumbnail(image);
      } finally {
        image.dispose();
      }
      await model.cacheThumbnail(_attachment, bytes);
      return bytes;
    } catch (_) {
      return null;
    } finally {
      await document?.dispose();
      model.releaseAttachmentTempFile(path);
    }
  }

  /// Decrypts the whole video, since the protocol can't fetch a partial slice.
  Future<Uint8List?> _generateVideoThumbnail(ItemsModel model) async {
    final path = await model.attachmentTempFilePath(widget.itemId, _attachment);
    if (path == null) return null;
    final Uint8List? bytes;
    try {
      bytes = await FcNativeVideoThumbnail().saveThumbnailToBytes(
        srcFile: path,
        width: 400,
        height: 400,
        quality: 60,
      );
    } finally {
      model.releaseAttachmentTempFile(path);
    }
    if (bytes != null) await model.cacheThumbnail(_attachment, bytes);
    return bytes;
  }

  @override
  Widget build(BuildContext context) {
    if (!hasThumbnail(_attachment)) return _nameTile(context);
    final kind = _attachment.kind;
    // A page is taller than the tile: show its top, not its middle.
    final alignment = kind == ItemKind.pdf
        ? Alignment.topCenter
        : Alignment.center;
    return ClipRRect(
      borderRadius: BorderRadius.circular(4),
      child: Stack(
        fit: StackFit.expand,
        children: [
          FutureBuilder<Uint8List?>(
            future: _thumbnail,
            builder: (context, snapshot) {
              final bytes = snapshot.data;
              final Widget child;
              if (bytes != null) {
                child = Image.memory(
                  bytes,
                  key: const ValueKey('thumbnail'),
                  fit: BoxFit.cover,
                  alignment: alignment,
                );
              } else if (_preview != null) {
                child = _PreviewImage(
                  key: const ValueKey('preview'),
                  preview: _preview!,
                );
              } else if (snapshot.connectionState == ConnectionState.done) {
                child = Center(
                  key: const ValueKey('icon'),
                  child: Icon(kindIcon(kind), size: 28),
                );
              } else {
                child = const Center(
                  key: ValueKey('loading'),
                  child: SizedBox(
                    width: 20,
                    height: 20,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                );
              }
              return AnimatedSwitcher(
                duration: const Duration(milliseconds: 250),
                layoutBuilder: (current, previous) => Stack(
                  fit: StackFit.expand,
                  children: [...previous, ?current],
                ),
                child: child,
              );
            },
          ),
          if (kind == ItemKind.video)
            const Center(
              child: Icon(
                Icons.play_circle_fill,
                size: 36,
                color: Colors.white70,
              ),
            ),
        ],
      ),
    );
  }

  Widget _nameTile(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: Theme.of(context).colorScheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(4),
      ),
      padding: const EdgeInsets.all(8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(kindIcon(_attachment.kind), size: 24),
          const SizedBox(height: 4),
          Expanded(
            child: Text(
              _attachment.name,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 12),
            ),
          ),
        ],
      ),
    );
  }
}

class _PreviewImage extends StatelessWidget {
  final Future<Uint8List> preview;

  const _PreviewImage({super.key, required this.preview});

  @override
  Widget build(BuildContext context) {
    return FutureBuilder<Uint8List>(
      future: preview,
      builder: (context, snapshot) {
        final bytes = snapshot.data;
        if (bytes == null) return const SizedBox.shrink();
        // Smooth upscaling of the tiny image is what makes it a blur.
        return Image.memory(
          bytes,
          fit: BoxFit.cover,
          filterQuality: FilterQuality.medium,
          gaplessPlayback: true,
        );
      },
    );
  }
}
