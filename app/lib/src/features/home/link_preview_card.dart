// Renders a link item's fetched preview (title/description/image/favicon)
// when Settings > "Show link previews" is on, otherwise (or on a total
// fetch miss) renders `fallback` unchanged — used by both the grid tile
// (`item_card.dart`, `compact: true`) and the full item viewer
// (`item_viewer.dart`).
import 'package:flutter/material.dart';
import 'package:provider/provider.dart';

import '../../core/services/link_preview.dart';

class LinkPreviewCard extends StatefulWidget {
  final Uri uri;
  final Widget fallback;
  final bool compact;

  const LinkPreviewCard({super.key, required this.uri, required this.fallback, this.compact = false});

  @override
  State<LinkPreviewCard> createState() => _LinkPreviewCardState();
}

class _LinkPreviewCardState extends State<LinkPreviewCard> {
  Future<LinkPreview?>? _future;

  @override
  Widget build(BuildContext context) {
    final service = context.watch<LinkPreviewService>();
    if (!service.enabled) return widget.fallback;
    // Started lazily here (not in initState) so flipping the setting off
    // and back on doesn't leave a stale request from before — `_future` is
    // only ever created while `enabled` is actually true.
    _future ??= service.preview(widget.uri);
    return FutureBuilder<LinkPreview?>(
      future: _future,
      builder: (context, snapshot) {
        final preview = snapshot.data;
        if (preview == null || preview.isEmpty) return widget.fallback;
        return widget.compact ? _CompactPreview(uri: widget.uri, preview: preview) : _FullPreview(uri: widget.uri, preview: preview);
      },
    );
  }
}

/// A page's favicon, or a generic globe icon if there's none / it fails to
/// load — never falls all the way back to nothing, since the whole point of
/// showing it is a bit of visual identity even on a title/description-only
/// preview with no og:image.
class _Favicon extends StatelessWidget {
  final Uri? url;
  final double size;

  const _Favicon({required this.url, required this.size});

  @override
  Widget build(BuildContext context) {
    final url = this.url;
    if (url == null) return Icon(Icons.public, size: size);
    return Image.network(
      url.toString(),
      width: size,
      height: size,
      errorBuilder: (context, error, stackTrace) => Icon(Icons.public, size: size),
    );
  }
}

/// Grid-tile rendering. Two shapes, depending on what the fetch found:
/// - An `og:image` fills the whole tile (matching how an image/video
///   thumbnail looks) with the title captioned over the bottom edge.
/// - No image, but a title/description: a compact text card — favicon +
///   host, then title, then description — rather than collapsing straight
///   to plain link text. Most ordinary pages (blogs, docs, etc.) don't set
///   `og:image` but do have a title and description, so this is the common
///   case, not a rare fallback.
class _CompactPreview extends StatelessWidget {
  final Uri uri;
  final LinkPreview preview;

  const _CompactPreview({required this.uri, required this.preview});

  @override
  Widget build(BuildContext context) {
    final image = preview.imageUrl;
    if (image != null) return _imageCard(image);
    return _textCard(context);
  }

  Widget _imageCard(Uri image) {
    return ClipRRect(
      borderRadius: BorderRadius.circular(4),
      child: Stack(
        fit: StackFit.expand,
        children: [
          Image.network(
            image.toString(),
            fit: BoxFit.cover,
            errorBuilder: (context, error, stackTrace) => _textCard(context),
          ),
          Positioned(
            left: 0,
            right: 0,
            bottom: 0,
            child: Container(
              padding: const EdgeInsets.fromLTRB(6, 16, 6, 4),
              decoration: const BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Colors.transparent, Colors.black87],
                ),
              ),
              child: Text(
                preview.title ?? uri.host,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(color: Colors.white, fontSize: 12),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _textCard(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(2),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // The full link, not just the host — a text card (no og:image) has
          // the room for it, and title/description alone are often
          // identical across links to the same site (e.g. a generic
          // "r/subreddit" og:title), so this is what actually tells two
          // saved links apart at a glance.
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(padding: const EdgeInsets.only(top: 2), child: _Favicon(url: preview.faviconUrl, size: 14)),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  uri.toString(),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          if (preview.title != null)
            Text(
              preview.title!,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
            ),
          if (preview.description != null) ...[
            const SizedBox(height: 2),
            Text(
              preview.description!,
              maxLines: 4,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall,
            ),
          ],
        ],
      ),
    );
  }
}

/// Full item-viewer rendering: favicon + host, then image (if any), then
/// title/description — the raw URL/open-link `InkWell` stays the caller's
/// responsibility below this, so it remains the actual tap target
/// regardless of preview success.
class _FullPreview extends StatelessWidget {
  final Uri uri;
  final LinkPreview preview;

  const _FullPreview({required this.uri, required this.preview});

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      mainAxisSize: MainAxisSize.min,
      children: [
        Row(
          children: [
            _Favicon(url: preview.faviconUrl, size: 16),
            const SizedBox(width: 8),
            Expanded(
              child: Text(uri.host, maxLines: 1, overflow: TextOverflow.ellipsis, style: Theme.of(context).textTheme.bodySmall),
            ),
          ],
        ),
        if (preview.imageUrl != null) ...[
          const SizedBox(height: 8),
          ClipRRect(
            borderRadius: BorderRadius.circular(8),
            child: Image.network(
              preview.imageUrl.toString(),
              fit: BoxFit.cover,
              width: double.infinity,
              height: 180,
              errorBuilder: (context, error, stackTrace) => const SizedBox.shrink(),
            ),
          ),
        ],
        if (preview.title != null) ...[
          const SizedBox(height: 8),
          Text(preview.title!, style: Theme.of(context).textTheme.titleMedium),
        ],
        if (preview.description != null) ...[
          const SizedBox(height: 4),
          Text(preview.description!, maxLines: 3, overflow: TextOverflow.ellipsis, style: Theme.of(context).textTheme.bodySmall),
        ],
        const SizedBox(height: 12),
      ],
    );
  }
}
