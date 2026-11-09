import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/attachment_store.dart';
import '../../core/services/previews.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/audio_wave.dart';
import 'audio_wave_view.dart';

export '../../core/services/attachment_store.dart' show hasThumbnail;

IconData kindIcon(ItemKind kind) => switch (kind) {
  ItemKind.link => Icons.link,
  ItemKind.image => Icons.image_outlined,
  ItemKind.video => Icons.videocam_outlined,
  ItemKind.audio => Icons.audiotrack_outlined,
  ItemKind.pdf => Icons.picture_as_pdf_outlined,
  ItemKind.file => Icons.attach_file,
  ItemKind.text => Icons.notes,
};

/// An attachment's thumbnail, filling its box. Shows the ThumbHash preview
/// right away and fades to the real thumbnail once it's ready. Attachments
/// without a thumbnail show their icon and name.
class AttachmentThumbnail extends StatefulWidget {
  final String itemId;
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
  Listenable? _sources;

  /// The last attempt threw, e.g. because the file isn't on this device yet
  /// and no device that has it was reachable.
  bool _failed = false;

  AttachmentView get _attachment => widget.attachment;

  @override
  void initState() {
    super.initState();
    final preview = _attachment.preview;
    if (preview != null) _preview = renderPreview(preview);
    if (!hasThumbnail(_attachment)) return;
    final items = context.read<ItemsModel>();
    _sources = items.attachmentSourcesChanged..addListener(_retry);
    _load(items);
  }

  @override
  void dispose() {
    _sources?.removeListener(_retry);
    super.dispose();
  }

  void _load(ItemsModel items) {
    _failed = false;
    // A card scrolled away before its turn drops its job.
    final thumbnail = items.thumbnail(
      widget.itemId,
      _attachment,
      cancelled: () => !mounted,
    );
    _thumbnail = thumbnail;
    thumbnail.then(
      (_) {},
      onError: (Object _) {
        if (_thumbnail == thumbnail) _failed = true;
      },
    );
  }

  void _retry() {
    if (!_failed || !mounted) return;
    setState(() => _load(context.read<ItemsModel>()));
  }

  @override
  Widget build(BuildContext context) {
    if (!hasThumbnail(_attachment)) return _nameTile(context);
    final kind = _attachment.kind;
    if (kind == ItemKind.audio) {
      return FutureBuilder<Uint8List?>(
        future: _thumbnail,
        builder: (context, snapshot) {
          final bytes = snapshot.data;
          return AudioTile(
            name: _attachment.name,
            wave: bytes == null ? null : AudioWave.decode(bytes),
            loading: snapshot.connectionState != ConnectionState.done,
          );
        },
      );
    }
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
