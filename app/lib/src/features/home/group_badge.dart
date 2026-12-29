import 'package:material_ui/material_ui.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/corners.dart';
import 'attachment_thumbnail.dart';
import 'group_card.dart';

/// Emoji and flags are symbols. The analyzer doesn't know the narrower
/// properties for them.
final _pictograph = RegExp(r'^\p{So}', unicode: true);
final _betweenWords = RegExp(r'[^\p{L}\p{M}\p{N}]+', unicode: true);

/// Up to two letters that stand for [title], or the emoji it starts with.
/// Empty if it has neither.
String groupInitials(String title) {
  final first = title.trim().characters.firstOrNull;
  if (first == null) return '';
  if (_pictograph.hasMatch(first)) return first;
  final words = title.split(_betweenWords).where((word) => word.isNotEmpty);
  if (words.isEmpty) return '';
  final initials = words.length == 1
      ? words.first.characters.take(2)
      : words.take(2).map((word) => word.characters.first);
  final joined = initials.join();
  return joined.characters.first.toUpperCase() +
      joined.characters.skip(1).string;
}

/// Tells a group apart at a glance. A named one gets its initials on a colour
/// of its own, the same on every device. Others show their first picture, or
/// their initials without a colour.
class GroupBadge extends StatelessWidget {
  final String groupId;

  /// Oldest first.
  final List<ItemView> members;

  const GroupBadge({super.key, required this.groupId, required this.members});

  static const size = 24.0;
  static const _hues = 12;

  @override
  Widget build(BuildContext context) {
    final first = members.first;
    final named = first.groupName != null;
    if (!named) {
      for (final attachment in first.attachments) {
        if (attachment.kind != ItemKind.image) continue;
        return SizedBox.square(
          dimension: size,
          child: AttachmentThumbnail(
            key: ValueKey(attachment.blobId),
            itemId: first.id,
            attachment: attachment,
          ),
        );
      }
    }
    final scheme = Theme.of(context).colorScheme;
    final dark = scheme.brightness == Brightness.dark;
    // Not hashCode, which may differ between devices.
    final hash = groupId.codeUnits.fold(0, (h, c) => (h * 31 + c) & 0xffffff);
    final hue = (hash % _hues) * 360 / _hues;
    final background = named
        ? HSLColor.fromAHSL(
            1,
            hue,
            dark ? 0.35 : 0.55,
            dark ? 0.3 : 0.84,
          ).toColor()
        : scheme.surfaceContainerHighest;
    final foreground = named
        ? HSLColor.fromAHSL(1, hue, 0.6, dark ? 0.88 : 0.2).toColor()
        : scheme.onSurfaceVariant;
    final initials = groupInitials(groupTitle(members));
    return Container(
      width: size,
      height: size,
      alignment: Alignment.center,
      decoration: BoxDecoration(color: background, borderRadius: Corners.part),
      child: initials.isEmpty
          ? Icon(Icons.folder_outlined, size: 16, color: foreground)
          : ExcludeSemantics(
              child: Text(
                initials,
                maxLines: 1,
                // The badge doesn't grow with the text size.
                textScaler: TextScaler.noScaling,
                style: TextStyle(
                  fontSize: 11,
                  height: 1,
                  fontWeight: FontWeight.w600,
                  color: foreground,
                ),
              ),
            ),
    );
  }
}
