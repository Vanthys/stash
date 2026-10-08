// A single grid tile — a lightweight preview (image thumbnail, or an icon
// for everything else) plus a footer with sync status, relative time, and
// quick actions. Tapping always opens the full `ItemViewerPage` — including
// for links, now that a link card can show a real preview (title/
// description/image) worth landing on before committing to leaving the app;
// the footer's dedicated open button is the one-tap-to-browser shortcut.
import 'dart:async';
import 'dart:convert';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';
import 'package:fc_native_video_thumbnail/fc_native_video_thumbnail.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/relative_time.dart';
import '../../rust/api.dart';
import 'item_kind.dart';
import 'item_viewer.dart';
import 'link_preview_card.dart';
import 'note_markdown.dart';

class ItemCard extends StatefulWidget {
  final ItemView item;
  const ItemCard({super.key, required this.item});

  @override
  State<ItemCard> createState() => _ItemCardState();
}

class _ItemCardState extends State<ItemCard> {
  Future<Uint8List?>? _thumbnailBytes;
  ItemKind get _kind => classify(widget.item);

  // `fc_native_video_thumbnail` covers Android/iOS/macOS/Windows/Linux —
  // only web has no backend, and this app doesn't target web.
  bool get _supportsVideoThumbnail => !kIsWeb;
  // Link is included here too — `_preview()`'s link branch is fully
  // self-contained (it includes its own icon+text fallback layout when
  // there's no preview image), so the outer icon/spacing this flag
  // otherwise adds above `_preview()` would just duplicate it.
  bool get _showsThumbnail =>
      _kind == ItemKind.image ||
      (_kind == ItemKind.video && _supportsVideoThumbnail) ||
      _kind == ItemKind.pdf ||
      _kind == ItemKind.link;

  @override
  void initState() {
    super.initState();
    if (_kind == ItemKind.image) {
      _thumbnailBytes = context.read<StashService>().thumbnailBytes(widget.item.id);
    } else if (_kind == ItemKind.video && _supportsVideoThumbnail) {
      _thumbnailBytes = _loadVideoThumbnail();
    } else if (_kind == ItemKind.pdf) {
      _thumbnailBytes = _loadPdfThumbnail();
    }
  }

  /// Renders the first page, white background, as a PNG — same shape as
  /// the video path: decrypt to the cached temp file, produce a small
  /// image once, cache it via `StashService.cacheThumbnail`. `null` (corrupt
  /// or password-protected PDF) falls back to the plain file icon.
  Future<Uint8List?> _loadPdfThumbnail() async {
    final service = context.read<StashService>();
    final cached = await service.cachedThumbnail(widget.item.id);
    if (cached != null) return cached;
    final path = await service.attachmentTempFilePath(widget.item);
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
      final data = await image.toByteData(format: ui.ImageByteFormat.png);
      image.dispose();
      final bytes = data?.buffer.asUint8List();
      if (bytes != null) await service.cacheThumbnail(widget.item.id, bytes);
      return bytes;
    } catch (_) {
      return null;
    } finally {
      await document?.dispose();
    }
  }

  /// Decrypts the whole video to a temp file (no way to fetch just a
  /// preview-sized slice at the protocol level) and pulls one frame from it
  /// — costly the first time for a large video, but `attachmentTempFilePath`
  /// caches the file, the extracted frame itself is cached via
  /// `StashService.cacheThumbnail`, and `_thumbnailBytes` isn't re-fetched on
  /// rebuild.
  Future<Uint8List?> _loadVideoThumbnail() async {
    final service = context.read<StashService>();
    final cached = await service.cachedThumbnail(widget.item.id);
    if (cached != null) return cached;
    final path = await service.attachmentTempFilePath(widget.item);
    if (path == null) return null;
    final bytes = await FcNativeVideoThumbnail().saveThumbnailToBytes(
      srcFile: path,
      width: 400,
      height: 400,
      quality: 60,
    );
    if (bytes != null) await service.cacheThumbnail(widget.item.id, bytes);
    return bytes;
  }

  String get _text => utf8.decode(widget.item.inlinePayload, allowMalformed: true);

  Future<void> _copy(BuildContext context) async {
    await Clipboard.setData(ClipboardData(text: _text));
    if (context.mounted) ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied')));
  }

  Future<void> _openLink(BuildContext context) async {
    final uri = Uri.tryParse(_text);
    if (uri == null || !await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Could not open link')));
      }
    }
  }

  void _openViewer(BuildContext context, {bool edit = false}) {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => ItemViewerPage(item: widget.item, startEditing: edit),
      ),
    );
  }

  IconData get _icon => switch (_kind) {
    ItemKind.link => Icons.link,
    ItemKind.image => Icons.image_outlined,
    ItemKind.video => Icons.videocam_outlined,
    ItemKind.pdf => Icons.picture_as_pdf_outlined,
    ItemKind.file => Icons.attach_file,
    ItemKind.text => Icons.notes,
  };

  Widget _preview(BuildContext context) {
    // Not `_showsThumbnail` — that also covers link items now (see its
    // doc), but `_thumbnailBytes` is only ever populated for image/video
    // (in `initState`, under this same condition); the link case is handled
    // separately below.
    if (_kind == ItemKind.image || _kind == ItemKind.pdf || (_kind == ItemKind.video && _supportsVideoThumbnail)) {
      return FutureBuilder<Uint8List?>(
        future: _thumbnailBytes,
        builder: (context, snapshot) {
          final bytes = snapshot.data;
          if (bytes == null) {
            return snapshot.connectionState == ConnectionState.done
                ? Icon(_icon, size: 28)
                : const Center(child: SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2)));
          }
          final image = ClipRRect(
            borderRadius: BorderRadius.circular(4),
            // A page is taller than the tile: show its top, not its middle.
            child: Image.memory(
              bytes,
              fit: BoxFit.cover,
              alignment: _kind == ItemKind.pdf ? Alignment.topCenter : Alignment.center,
              width: double.infinity,
              height: double.infinity,
            ),
          );
          if (_kind != ItemKind.video) return image;
          return Stack(
            fit: StackFit.expand,
            children: [image, const Center(child: Icon(Icons.play_circle_fill, size: 36, color: Colors.white70))],
          );
        },
      );
    }
    if (_kind == ItemKind.link) {
      // Reproduces the plain-text-link look exactly (icon, then the URL) so
      // it's indistinguishable from before whenever there's no preview
      // image to show instead (previews off, fetch failed, no og:image).
      final fallback = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(_icon, size: 28),
          const SizedBox(height: 8),
          Expanded(
            child: Text(
              _text,
              maxLines: 6,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 13, color: Colors.blue, decoration: TextDecoration.underline),
            ),
          ),
        ],
      );
      final uri = Uri.tryParse(_text);
      if (uri == null) return fallback;
      return LinkPreviewCard(uri: uri, fallback: fallback, compact: true);
    }
    if (_kind == ItemKind.video || _kind == ItemKind.file) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(_icon, size: 28),
          const SizedBox(height: 8),
          Text(widget.item.contentType, maxLines: 3, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13)),
        ],
      );
    }
    // Text note: rendered Markdown, cut off at the tile's height with a fade
    // rather than an ellipsis (a rendered note has no "line" to ellipsize).
    // Laid out at its natural height and clipped, so a long note doesn't
    // overflow the tile; touch-transparent, so a tap still opens the viewer.
    return IgnorePointer(
      child: ShaderMask(
        blendMode: BlendMode.dstIn,
        shaderCallback: (bounds) => const LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          stops: [0.75, 1],
          colors: [Colors.black, Colors.transparent],
        ).createShader(bounds),
        child: ClipRect(
          child: OverflowBox(
            alignment: Alignment.topLeft,
            maxHeight: double.infinity,
            child: NoteMarkdown(data: _text, compact: true),
          ),
        ),
      ),
    );
  }

  Widget _statusIcon(BuildContext context, StashService service, TransferProgressInfo? progress) {
    if (progress != null) {
      final pct = progress.fraction;
      final verb = progress.direction == TransferDirection.upload ? 'Uploading' : 'Downloading';
      return Tooltip(
        message: pct != null ? '$verb — ${(pct * 100).round()}%' : verb,
        child: SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2, value: pct)),
      );
    }
    final synced = widget.item.synced;
    final icon = Icon(
      synced ? Icons.cloud_done_outlined : Icons.cloud_off_outlined,
      size: 14,
      color: synced ? Colors.green : Theme.of(context).colorScheme.error,
    );
    if (synced) {
      return Tooltip(message: 'Sent to the group', child: icon);
    }
    return Tooltip(
      message: 'Local only — tap to retry',
      child: InkWell(onTap: () => service.retrySyncItem(widget.item.id), child: icon),
    );
  }

  /// A single overflow menu for edit/copy/open/delete instead of a row of icons —
  /// a link card was up to three (copy, open, delete) on top of the status
  /// icon and timestamp, which crowded the footer. Delete is still also
  /// reachable via long-press on the whole card, same as before.
  Widget _actionsMenu(BuildContext context, StashService service) {
    return PopupMenuButton<VoidCallback>(
      icon: const Icon(Icons.more_vert, size: 18),
      padding: EdgeInsets.zero,
      tooltip: 'More',
      onSelected: (action) => action(),
      itemBuilder: (context) => [
        if (_kind == ItemKind.text)
          PopupMenuItem(
            value: () => _openViewer(context, edit: true),
            child: const ListTile(
              leading: Icon(Icons.edit_outlined),
              title: Text('Edit'),
              contentPadding: EdgeInsets.zero,
            ),
          ),
        if (_kind == ItemKind.text || _kind == ItemKind.link)
          PopupMenuItem(
            value: () => _copy(context),
            child: const ListTile(leading: Icon(Icons.copy), title: Text('Copy'), contentPadding: EdgeInsets.zero),
          ),
        if (_kind == ItemKind.link)
          PopupMenuItem(
            value: () => _openLink(context),
            child: const ListTile(leading: Icon(Icons.open_in_new), title: Text('Open link'), contentPadding: EdgeInsets.zero),
          ),
        PopupMenuItem(
          value: () => _confirmRemove(context, service),
          child: ListTile(
            leading: Icon(Icons.delete_outline, color: Theme.of(context).colorScheme.error),
            title: Text('Delete', style: TextStyle(color: Theme.of(context).colorScheme.error)),
            contentPadding: EdgeInsets.zero,
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final item = widget.item;
    final progress = service.transferProgress[base64Encode(item.id)];
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: () => _openViewer(context),
        onLongPress: () => _confirmRemove(context, service),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (!_showsThumbnail) Icon(_icon, size: 28) else const SizedBox.shrink(),
              if (!_showsThumbnail) const SizedBox(height: 8),
              Expanded(child: _preview(context)),
              if (progress != null) ...[
                const SizedBox(height: 4),
                ClipRRect(
                  borderRadius: BorderRadius.circular(2),
                  child: LinearProgressIndicator(minHeight: 3, value: progress.fraction),
                ),
              ],
              const SizedBox(height: 4),
              Row(
                children: [
                  _statusIcon(context, service, progress),
                  const SizedBox(width: 4),
                  Expanded(
                    child: Tooltip(
                      message: formatAbsolute(DateTime.fromMillisecondsSinceEpoch(item.createdAtMs.toInt())),
                      child: Text(
                        formatRelative(DateTime.fromMillisecondsSinceEpoch(item.createdAtMs.toInt())),
                        style: Theme.of(context).textTheme.bodySmall,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ),
                  _actionsMenu(context, service),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _confirmRemove(BuildContext context, StashService service) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Remove item?'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Remove')),
        ],
      ),
    );
    if (confirmed == true) {
      await service.removeItem(widget.item.id);
    }
  }
}
