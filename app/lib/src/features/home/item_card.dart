import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/item_ids.dart';
import '../../core/utils/relative_time.dart';
import '../../rust_api.dart';
import 'attachment_thumbnail.dart';
import 'attachment_viewer.dart';
import 'burn_badge.dart';
import 'item_viewer.dart';
import 'link_preview_card.dart';
import 'note_markdown.dart';

/// Opens an item: a lone attachment straight in its viewer, anything else in the item viewer.
void openItem(BuildContext context, ItemView item, {bool edit = false}) {
  final lone = item.attachments.length == 1 && item.text.isEmpty && !edit;
  Navigator.of(context).push(
    MaterialPageRoute(
      builder: (_) => lone
          ? AttachmentViewerPage(
              itemId: item.id,
              attachment: item.attachments.single,
            )
          : ItemViewerPage(item: item, startEditing: edit),
    ),
  );
}

class ItemCard extends StatelessWidget {
  final ItemView item;
  const ItemCard({super.key, required this.item});

  ItemKind get _kind => item.kind;

  Future<void> _copy(BuildContext context) async {
    await Clipboard.setData(ClipboardData(text: item.text));
    if (context.mounted) {
      ScaffoldMessenger.of(context)
          .showSnackBar(const SnackBar(content: Text('Copied')));
    }
  }

  Future<void> _openLink(BuildContext context) async {
    final uri = Uri.tryParse(item.text.trim());
    if (uri == null ||
        !await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      if (context.mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('Could not open link')));
      }
    }
  }

  Widget _content(BuildContext context) {
    final attachments = item.attachments;
    if (attachments.isEmpty) return _kind == ItemKind.link ? _link() : _note();
    if (attachments.length == 1 && item.text.isEmpty) {
      return AttachmentThumbnail(
        itemId: item.id,
        attachment: attachments.single,
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(
          child: _AttachmentMosaic(itemId: item.id, attachments: attachments),
        ),
        if (item.text.isNotEmpty) ...[
          const SizedBox(height: 6),
          Text(
            item.text,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 13),
          ),
        ],
      ],
    );
  }

  Widget _link() {
    final url = item.text.trim();
    final fallback = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Icon(Icons.link, size: 28),
        const SizedBox(height: 8),
        Expanded(
          child: Text(
            url,
            maxLines: 6,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(
              fontSize: 13,
              color: Colors.blue,
              decoration: TextDecoration.underline,
            ),
          ),
        ),
      ],
    );
    final uri = Uri.tryParse(url);
    if (uri == null) return fallback;
    return LinkPreviewCard(uri: uri, fallback: fallback, compact: true);
  }

  /// Only a prefix is laid out, at natural height, clipped and faded out at the bottom.
  Widget _note() {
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
            child: NoteMarkdown(data: notePreview(item.text), compact: true),
          ),
        ),
      ),
    );
  }

  Widget _statusIcon(
    BuildContext context,
    ItemsModel service,
    TransferProgressInfo? progress,
  ) {
    if (progress != null) {
      final pct = progress.fraction;
      final verb = progress.direction == TransferDirection.upload
          ? 'Uploading'
          : 'Downloading';
      return Tooltip(
        message: pct != null ? '$verb — ${(pct * 100).round()}%' : verb,
        child: SizedBox(
          width: 14,
          height: 14,
          child: CircularProgressIndicator(strokeWidth: 2, value: pct),
        ),
      );
    }
    final synced = item.synced;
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
      child: InkWell(onTap: () => service.retrySyncItem(item.id), child: icon),
    );
  }

  Widget _actionsMenu(BuildContext context, ItemsModel service) {
    return PopupMenuButton<VoidCallback>(
      icon: const Icon(Icons.more_vert, size: 18),
      padding: EdgeInsets.zero,
      tooltip: 'More',
      onSelected: (action) => action(),
      // `_`, not `context`: the actions run after the menu's route is gone.
      itemBuilder: (_) => [
        PopupMenuItem(
          value: () => openItem(context, item, edit: true),
          child: ListTile(
            leading: const Icon(Icons.edit_outlined),
            title: Text(item.attachments.isEmpty ? 'Edit' : 'Edit text'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        if (item.text.isNotEmpty)
          PopupMenuItem(
            value: () => _copy(context),
            child: const ListTile(
              leading: Icon(Icons.copy),
              title: Text('Copy'),
              contentPadding: EdgeInsets.zero,
            ),
          ),
        if (_kind == ItemKind.link)
          PopupMenuItem(
            value: () => _openLink(context),
            child: const ListTile(
              leading: Icon(Icons.open_in_new),
              title: Text('Open link'),
              contentPadding: EdgeInsets.zero,
            ),
          ),
        if (service.groupOf(item) != null)
          PopupMenuItem(
            value: () => service.setItemsGroup([item.id], null),
            child: const ListTile(
              leading: Icon(Icons.output),
              title: Text('Remove from group'),
              contentPadding: EdgeInsets.zero,
            ),
          ),
        PopupMenuItem(
          value: () => confirmRemoveItem(context, item.id),
          child: ListTile(
            leading: Icon(
              Icons.delete_outline,
              color: Theme.of(context).colorScheme.error,
            ),
            title: Text(
              'Delete',
              style: TextStyle(color: Theme.of(context).colorScheme.error),
            ),
            contentPadding: EdgeInsets.zero,
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<ItemsModel>();
    final progress = service.transferProgress(item.id);
    return Card(
      clipBehavior: Clip.antiAlias,
      child: Stack(
        children: [
          Positioned.fill(child: _body(context, service, progress)),
          if (item.expiresAtMs != null)
            Positioned(
              top: 6,
              right: 6,
              child: BurnBadge(expiresAtMs: item.expiresAtMs!),
            ),
        ],
      ),
    );
  }

  Widget _body(
    BuildContext context,
    ItemsModel service,
    ValueListenable<TransferProgressInfo?> progress,
  ) {
    return InkWell(
      onTap: () => openItem(context, item),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Links draw their own icon, attachments their thumbnails.
            if (_kind == ItemKind.text && item.attachments.isEmpty) ...[
              const Icon(Icons.notes, size: 28),
              const SizedBox(height: 8),
            ],
            Expanded(child: _content(context)),
            ValueListenableBuilder(
              valueListenable: progress,
              builder: (context, progress, _) => progress == null
                  ? const SizedBox.shrink()
                  : Padding(
                      padding: const EdgeInsets.only(top: 4),
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(2),
                        child: LinearProgressIndicator(
                          minHeight: 3,
                          value: progress.fraction,
                        ),
                      ),
                    ),
            ),
            const SizedBox(height: 4),
            Row(
              children: [
                ValueListenableBuilder(
                  valueListenable: progress,
                  builder: (context, progress, _) =>
                      _statusIcon(context, service, progress),
                ),
                const SizedBox(width: 4),
                Expanded(
                  child: Tooltip(
                    message: formatAbsolute(
                      DateTime.fromMillisecondsSinceEpoch(
                        item.createdAtMs.toInt(),
                      ),
                    ),
                    child: Text(
                      formatRelative(
                        DateTime.fromMillisecondsSinceEpoch(
                          item.createdAtMs.toInt(),
                        ),
                      ),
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
    );
  }
}

Future<void> confirmRemoveItem(BuildContext context, Uint8List id) async {
  final service = context.read<ItemsModel>();
  final confirmed = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: const Text('Remove item?'),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: const Text('Cancel'),
        ),
        TextButton(
          onPressed: () => Navigator.pop(context, true),
          child: const Text('Remove'),
        ),
      ],
    ),
  );
  if (confirmed == true) await service.removeItem(id);
}

/// Up to four attachments in a grid, the last one marked with how many more there are.
class _AttachmentMosaic extends StatelessWidget {
  final Uint8List itemId;
  final List<AttachmentView> attachments;

  const _AttachmentMosaic({required this.itemId, required this.attachments});

  static const _maxTiles = 4;

  @override
  Widget build(BuildContext context) {
    final shown = attachments.take(_maxTiles).toList();
    final hidden = attachments.length - shown.length;
    Widget tile(int index) {
      final thumbnail = AttachmentThumbnail(
        // By content: each event brings a new list instance.
        key: ValueKey(idKey(shown[index].blobId)),
        itemId: itemId,
        attachment: shown[index],
      );
      if (hidden == 0 || index != shown.length - 1) return thumbnail;
      return Stack(
        fit: StackFit.expand,
        children: [
          thumbnail,
          ColoredBox(
            color: Colors.black54,
            child: Center(
              child: Text(
                '+$hidden',
                style: const TextStyle(color: Colors.white, fontSize: 20),
              ),
            ),
          ),
        ],
      );
    }

    const gap = SizedBox(width: 4, height: 4);
    Widget row(List<int> indices) => Expanded(
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (i, index) in indices.indexed) ...[
            if (i > 0) gap,
            Expanded(child: tile(index)),
          ],
        ],
      ),
    );
    return switch (shown.length) {
      1 => tile(0),
      2 => Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Expanded(child: tile(0)),
          gap,
          Expanded(child: tile(1)),
        ],
      ),
      3 => Column(
        children: [
          row([0, 1]),
          gap,
          row([2]),
        ],
      ),
      _ => Column(
        children: [
          row([0, 1]),
          gap,
          row([2, 3]),
        ],
      ),
    };
  }
}

/// A card shows a few lines, so only a prefix cut at a line boundary is rendered; cost stays flat as notes grow.
String notePreview(String text, {int maxChars = 1500, int maxLines = 40}) {
  if (text.length <= maxChars && '\n'.allMatches(text).length < maxLines) {
    return text;
  }
  final head = text.substring(
    0,
    text.length < maxChars ? text.length : maxChars,
  );
  var end = 0;
  for (var lines = 0; lines < maxLines; lines++) {
    final next = head.indexOf('\n', end);
    if (next < 0) return end == 0 ? head : head.substring(0, end);
    end = next + 1;
  }
  return head.substring(0, end);
}
