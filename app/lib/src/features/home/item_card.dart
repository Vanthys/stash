import 'dart:async';
import 'dart:math' show max;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:provider/provider.dart';

import '../../core/services/desktop_layout.dart';
import '../../core/services/stash_service.dart';
import '../../core/ui/actions.dart';
import '../../core/ui/confirm.dart';
import '../../core/ui/corners.dart';
import '../../core/ui/item_kind.dart';
import '../../core/ui/menu.dart';
import '../../core/utils/relative_time.dart';
import 'attachment_thumbnail.dart';
import 'attachment_viewer.dart';
import 'burn_badge.dart';
import 'group_card.dart';
import 'group_moves.dart';
import 'item_opener.dart';
import 'item_status.dart';
import 'item_viewer.dart';
import 'link_preview_card.dart';
import 'note_markdown.dart';
import 'note_syntax.dart';

/// Opens an item: a lone attachment straight in its viewer, anything else in the item viewer.
/// Wide windows show it with the cards, others in a page of its own.
void openItem(BuildContext context, ItemView item, {bool edit = false}) {
  final lone = item.attachments.length == 1 && item.text.isEmpty && !edit;
  final opener = context.read<ItemOpener?>();
  if (opener != null && opener.enabled) {
    unawaited(opener.open(context, item, attachmentOnly: lone, edit: edit));
    return;
  }
  Navigator.of(context).push(
    MaterialPageRoute(
      builder: (_) => lone
          ? AttachmentViewerPage(itemId: item.id, attachments: item.attachments)
          : ItemViewerPage(item: item, startEditing: edit),
    ),
  );
}

class ItemCard extends StatelessWidget {
  final ItemView item;

  /// The group to name on the card, where it isn't shown otherwise.
  final String? groupName;
  final VoidCallback? onOpenGroup;

  const ItemCard({
    super.key,
    required this.item,
    this.groupName,
    this.onOpenGroup,
  });

  ItemKind get _kind => item.kind;

  Widget _content(BuildContext context) {
    final attachments = item.attachments;
    if (attachments.isEmpty) {
      return _kind == ItemKind.link ? _link(context) : _note();
    }
    if (attachments.length == 1 && item.text.isEmpty) {
      // The card's column aligns to the start: without this, a tile with
      // just an icon and a name is only as wide as the name.
      return SizedBox(
        width: double.infinity,
        child: AttachmentThumbnail(
          itemId: item.id,
          attachment: attachments.single,
        ),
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

  Widget _link(BuildContext context) {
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
            style: TextStyle(
              fontSize: 13,
              color: Theme.of(context).colorScheme.primary,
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
      color: synced
          ? Theme.of(context).colorScheme.primary
          : Theme.of(context).colorScheme.error,
    );
    if (synced) {
      return Tooltip(message: syncedNote, child: icon);
    }
    return Tooltip(
      message: retrySyncNote,
      child: InkWell(onTap: () => service.retrySyncItem(item.id), child: icon),
    );
  }

  Widget _actionsMenu(BuildContext context) {
    return PopupMenuButton<VoidCallback>(
      icon: const Icon(Icons.more_vert),
      iconSize: cardActionIconSize,
      padding: EdgeInsets.zero,
      style: cardMenuStyle,
      tooltip: 'More',
      onSelected: (action) => action(),
      // `_`, not `context`: the actions run after the menu's route is gone.
      itemBuilder: (_) => _itemMenuItems(context, item),
    );
  }

  /// What a mouse can do without opening the menu. On top of the content, which
  /// [_FadesBehindActions].
  Widget _hoverActions(BuildContext context) {
    Widget action(String tooltip, IconData icon, VoidCallback onPressed) =>
        IconButton(
          tooltip: tooltip,
          icon: Icon(icon, size: 22),
          color: Theme.of(context).colorScheme.onSurface,
          style: cardActionStyle.copyWith(
            fixedSize: const WidgetStatePropertyAll(
              Size.square(_FadesBehindActions.actionSize),
            ),
          ),
          onPressed: onPressed,
        );
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      spacing: 8,
      children: [
        if (_kind == ItemKind.link)
          action(
            'Open link',
            Icons.open_in_new,
            () => openLink(context, item.text),
          )
        else if (item.text.isNotEmpty)
          action('Copy', Icons.copy, () => copyText(context, item.text)),
        action(
          item.attachments.isEmpty ? 'Edit' : 'Edit text',
          Icons.edit_outlined,
          () => openItem(context, item, edit: true),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<ItemsModel>();
    final progress = service.transferProgress(item.id);
    final opened = context.select<ItemOpener?, bool>(
      (opener) => opener?.currentItem?.id == item.id,
    );
    final scheme = Theme.of(context).colorScheme;
    return Card(
      color: opened ? scheme.secondaryContainer : null,
      clipBehavior: Clip.antiAlias,
      child: _Hover(
        builder: (hovering) => Stack(
          children: [
            Positioned.fill(child: _body(context, service, progress, hovering)),
            if (item.expiresAtMs != null)
              Positioned(
                top: 6,
                right: 6,
                child: BurnBadge(expiresAtMs: item.expiresAtMs!),
              ),
          ],
        ),
      ),
    );
  }

  Widget _groupLabel(BuildContext context, String name) {
    final theme = Theme.of(context);
    final muted = theme.colorScheme.onSurfaceVariant;
    return Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Tooltip(
        message: 'Open group',
        child: InkWell(
          onTap: onOpenGroup,
          borderRadius: Corners.part,
          child: Row(
            children: [
              Icon(Icons.folder_outlined, size: 14, color: muted),
              const SizedBox(width: 4),
              Flexible(
                child: Text(
                  name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall?.copyWith(color: muted),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _body(
    BuildContext context,
    ItemsModel service,
    ValueListenable<TransferProgressInfo?> progress,
    ValueListenable<bool> hovering,
  ) {
    return InkWell(
      onTap: () => openItem(context, item),
      onSecondaryTapUp: (details) =>
          showItemMenu(context, item, details.globalPosition),
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Links draw their own icon, attachments their thumbnails.
            if (_kind == ItemKind.text && item.attachments.isEmpty) ...[
              Icon(ItemKind.text.icon, size: 28),
              const SizedBox(height: 8),
            ],
            Expanded(
              child: Stack(
                fit: StackFit.expand,
                children: [
                  ValueListenableBuilder(
                    valueListenable: hovering,
                    builder: (context, over, content) =>
                        _FadesBehindActions(enabled: over, child: content!),
                    child: _content(context),
                  ),
                  // Not in the middle, where a click is meant to open the card.
                  Align(
                    alignment: Alignment.bottomCenter,
                    child: ValueListenableBuilder(
                      valueListenable: hovering,
                      builder: (context, over, _) => over
                          ? _hoverActions(context)
                          : const SizedBox.shrink(),
                    ),
                  ),
                ],
              ),
            ),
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
            if (groupName case final name?) _groupLabel(context, name),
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
                      DateTime.fromMillisecondsSinceEpoch(item.createdAtMs),
                    ),
                    child: Text(
                      formatRelative(
                        DateTime.fromMillisecondsSinceEpoch(item.createdAtMs),
                      ),
                      style: Theme.of(context).textTheme.bodySmall,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
                _actionsMenu(context),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// Turns the lower end of a card's content see-through, for the buttons there.
class _FadesBehindActions extends StatefulWidget {
  final bool enabled;
  final Widget child;

  const _FadesBehindActions({required this.enabled, required this.child});

  static const actionSize = 40.0;

  @override
  State<_FadesBehindActions> createState() => _FadesBehindActionsState();
}

class _FadesBehindActionsState extends State<_FadesBehindActions> {
  /// Keeps a loaded thumbnail when the fade comes and goes.
  final _content = GlobalKey();

  static const _fade = 48.0;

  /// The mask reaches past the content, whose edges can lie between pixels.
  static const _bleed = 2.0;

  @override
  Widget build(BuildContext context) {
    final content = KeyedSubtree(key: _content, child: widget.child);
    if (!widget.enabled) return content;
    return Stack(
      clipBehavior: Clip.none,
      children: [
        Positioned.fill(
          left: -_bleed,
          top: -_bleed,
          right: -_bleed,
          bottom: -_bleed,
          child: ShaderMask(
            blendMode: BlendMode.dstIn,
            shaderCallback: (bounds) {
              final end =
                  bounds.height - _bleed - _FadesBehindActions.actionSize;
              return LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                stops: [
                  max(0, (end - _fade) / bounds.height),
                  max(0, end / bounds.height),
                ],
                colors: const [Colors.black, Color(0x26000000)],
              ).createShader(bounds);
            },
            child: Padding(
              padding: const EdgeInsets.all(_bleed),
              child: content,
            ),
          ),
        ),
      ],
    );
  }
}

/// Tells whether the mouse is over a card, without rebuilding all of it.
class _Hover extends StatefulWidget {
  final Widget Function(ValueNotifier<bool> hovering) builder;

  const _Hover({required this.builder});

  @override
  State<_Hover> createState() => _HoverState();
}

class _HoverState extends State<_Hover> {
  final _hovering = ValueNotifier(false);

  @override
  void dispose() {
    _hovering.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => MouseRegion(
    onEnter: (_) => _hovering.value = true,
    onExit: (_) => _hovering.value = false,
    child: widget.builder(_hovering),
  );
}

/// An item's menu where it is right-clicked, at [position] on the screen.
Future<void> showItemMenu(
  BuildContext context,
  ItemView item,
  Offset position,
) => showActionMenu(context, position, _itemMenuItems(context, item));

/// The actions run on [context], as the menu's own is gone by then.
List<PopupMenuEntry<VoidCallback>> _itemMenuItems(
  BuildContext context,
  ItemView item,
) {
  final model = context.read<ItemsModel>();
  final wide = usesDesktopLayout(MediaQuery.sizeOf(context).width);
  return [
    actionMenuItem(
      icon: Icons.edit_outlined,
      label: item.attachments.isEmpty ? 'Edit' : 'Edit text',
      shortcut: wide ? 'E' : null,
      onSelected: () => openItem(context, item, edit: true),
    ),
    if (item.text.isNotEmpty)
      actionMenuItem(
        icon: Icons.copy,
        label: 'Copy',
        onSelected: () => copyText(context, item.text),
      ),
    if (item.kind == ItemKind.link)
      actionMenuItem(
        icon: Icons.open_in_new,
        label: 'Open link',
        onSelected: () => openLink(context, item.text),
      ),
    if (model.groupOf(item) != null)
      actionMenuItem(
        icon: Icons.output,
        label: 'Remove from group',
        onSelected: () => ungroupItem(context, item),
      ),
    actionMenuItem(
      icon: Icons.delete_outline,
      label: 'Delete',
      shortcut: wide ? 'Del' : null,
      color: Theme.of(context).colorScheme.error,
      onSelected: () => confirmRemoveItem(context, item.id),
    ),
  ];
}

/// False if it stays.
Future<bool> confirmRemoveItem(BuildContext context, String id) async {
  final service = context.read<ItemsModel>();
  final confirmed = await confirm(
    context,
    title: 'Delete item?',
    content: 'It is deleted on every device.',
    confirmLabel: 'Delete',
    destructive: true,
    enterConfirms: true,
  );
  if (confirmed) await service.removeItem(id);
  return confirmed;
}

/// Up to four attachments in a grid, the last one marked with how many more there are.
class _AttachmentMosaic extends StatelessWidget {
  final String itemId;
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
        key: ValueKey(shown[index].blobId),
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
/// A display formula at the cut is kept whole, since half of one doesn't render.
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
    if (next < 0) break;
    end = next + 1;
  }
  if (end == 0) end = head.length;
  return text.substring(0, displayMathEnd(text, end) ?? end);
}
