import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/link_preview.dart';
import '../../core/ui/corners.dart';

class LinkPreviewCard extends StatefulWidget {
  final Uri uri;
  final Widget fallback;
  final bool compact;

  const LinkPreviewCard({
    super.key,
    required this.uri,
    required this.fallback,
    this.compact = false,
  });

  @override
  State<LinkPreviewCard> createState() => _LinkPreviewCardState();
}

class _LinkPreviewCardState extends State<LinkPreviewCard> {
  Future<LinkPreview?>? _future;

  @override
  void didUpdateWidget(LinkPreviewCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    // An edited link keeps this State.
    if (widget.uri != oldWidget.uri) _future = null;
  }

  @override
  Widget build(BuildContext context) {
    final service = context.watch<LinkPreviewService>();
    if (!service.enabled) return widget.fallback;
    // Started here, not in initState, so no request is made while previews are off.
    _future ??= service.preview(widget.uri);
    return FutureBuilder<LinkPreview?>(
      future: _future,
      builder: (context, snapshot) {
        final preview = snapshot.data;
        if (preview == null || preview.isEmpty) return widget.fallback;
        return widget.compact
            ? _CompactPreview(uri: widget.uri, preview: preview)
            : _FullPreview(uri: widget.uri, preview: preview);
      },
    );
  }
}

class _Favicon extends StatelessWidget {
  final Uri? url;
  final double size;

  const _Favicon({required this.url, required this.size});

  @override
  Widget build(BuildContext context) {
    final url = this.url;
    if (url == null) return Icon(Icons.language, size: size);
    return Image.network(
      url.toString(),
      width: size,
      height: size,
      errorBuilder: (context, error, stackTrace) =>
          Icon(Icons.language, size: size),
    );
  }
}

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
      borderRadius: Corners.part,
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
          // Full URL, not just the host: titles are often identical across one site.
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.only(top: 2),
                child: _Favicon(url: preview.faviconUrl, size: 14),
              ),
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
              child: Text(
                uri.host,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.bodySmall,
              ),
            ),
          ],
        ),
        if (preview.imageUrl != null) ...[
          const SizedBox(height: 8),
          ClipRRect(
            borderRadius: Corners.control,
            child: Image.network(
              preview.imageUrl.toString(),
              fit: BoxFit.cover,
              width: double.infinity,
              height: 180,
              errorBuilder: (context, error, stackTrace) =>
                  const SizedBox.shrink(),
            ),
          ),
        ],
        if (preview.title != null) ...[
          const SizedBox(height: 8),
          Text(preview.title!, style: Theme.of(context).textTheme.titleMedium),
        ],
        if (preview.description != null) ...[
          const SizedBox(height: 4),
          Text(
            preview.description!,
            maxLines: 3,
            overflow: TextOverflow.ellipsis,
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
        const SizedBox(height: 12),
      ],
    );
  }
}
