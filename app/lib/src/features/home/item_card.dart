// A single grid tile — a lightweight preview (image thumbnail, or an icon
// for everything else) plus a footer with sync status, relative time, and
// quick actions. Tapping opens the full `ItemViewerPage`, except for links,
// which open directly in the browser (that's the whole point of a link).
import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/relative_time.dart';
import '../../rust/api.dart';
import 'item_kind.dart';
import 'item_viewer.dart';

class ItemCard extends StatefulWidget {
  final ItemView item;
  const ItemCard({super.key, required this.item});

  @override
  State<ItemCard> createState() => _ItemCardState();
}

class _ItemCardState extends State<ItemCard> {
  Future<Uint8List?>? _thumbnailBytes;
  ItemKind get _kind => classify(widget.item);

  @override
  void initState() {
    super.initState();
    if (_kind == ItemKind.image) {
      _thumbnailBytes = context.read<StashService>().attachmentBytes(widget.item.id);
    }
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

  void _openViewer(BuildContext context) {
    Navigator.of(context).push(MaterialPageRoute(builder: (_) => ItemViewerPage(item: widget.item)));
  }

  IconData get _icon => switch (_kind) {
    ItemKind.link => Icons.link,
    ItemKind.image => Icons.image_outlined,
    ItemKind.video => Icons.videocam_outlined,
    ItemKind.file => Icons.attach_file,
    ItemKind.text => Icons.notes,
  };

  Widget _preview(BuildContext context) {
    if (_kind == ItemKind.image) {
      return FutureBuilder<Uint8List?>(
        future: _thumbnailBytes,
        builder: (context, snapshot) {
          final bytes = snapshot.data;
          if (bytes == null) {
            return snapshot.connectionState == ConnectionState.done
                ? Icon(_icon, size: 28)
                : const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2));
          }
          return ClipRRect(
            borderRadius: BorderRadius.circular(4),
            child: Image.memory(bytes, fit: BoxFit.cover, width: double.infinity),
          );
        },
      );
    }
    if (_kind == ItemKind.link) {
      return Text(
        _text,
        maxLines: 6,
        overflow: TextOverflow.ellipsis,
        style: const TextStyle(fontSize: 13, color: Colors.blue, decoration: TextDecoration.underline),
      );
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
    // Plain text note.
    return Text(_text, maxLines: 6, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13));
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

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final item = widget.item;
    final progress = service.transferProgress[base64Encode(item.id)];
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: () => _kind == ItemKind.link ? _openLink(context) : _openViewer(context),
        onLongPress: () => _confirmRemove(context, service),
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (_kind != ItemKind.image) Icon(_icon, size: 28) else const SizedBox.shrink(),
              if (_kind != ItemKind.image) const SizedBox(height: 8),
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
                  if (_kind == ItemKind.text || _kind == ItemKind.link)
                    IconButton(
                      visualDensity: VisualDensity.compact,
                      icon: const Icon(Icons.copy, size: 16),
                      onPressed: () => _copy(context),
                    ),
                  IconButton(
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.delete_outline, size: 18),
                    onPressed: () => _confirmRemove(context, service),
                  ),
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
