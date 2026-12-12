import 'package:material_ui/material_ui.dart';

import '../../core/services/stash_service.dart';
import '../../core/ui/item_kind.dart';
import '../../core/utils/format_bytes.dart';
import 'attachment_thumbnail.dart';
import 'attachment_viewer.dart';

class AttachmentTile extends StatelessWidget {
  final ItemView item;

  /// Which of the item's attachments.
  final int index;

  final Future<Map<String, AttachmentLocation>>? locations;

  const AttachmentTile({
    super.key,
    required this.item,
    required this.index,
    required this.locations,
  });

  /// Null while it isn't known.
  static String? _locationLabel(AttachmentLocation? location) =>
      switch (location) {
        AttachmentLocation.thisDevice => 'On this device',
        AttachmentLocation.relay => 'On the relay',
        AttachmentLocation.otherDevice => 'Only on another device',
        AttachmentLocation.unknown || null => null,
      };

  AttachmentView get attachment => item.attachments[index];

  @override
  Widget build(BuildContext context) {
    return ListTile(
      leading: SizedBox.square(
        dimension: 48,
        child: hasThumbnail(attachment)
            ? AttachmentThumbnail(itemId: item.id, attachment: attachment)
            : Icon(attachment.kind.icon),
      ),
      title: Text(attachment.name, overflow: TextOverflow.ellipsis),
      subtitle: FutureBuilder(
        future: locations,
        builder: (context, snapshot) {
          final where = _locationLabel(snapshot.data?[attachment.blobId]);
          final size = formatBytes(attachment.sizeBytes);
          return Text(where == null ? size : '$size · $where');
        },
      ),
      trailing: IconButton(
        tooltip: 'Save',
        icon: Icon(saveIcon),
        onPressed: () => saveAttachment(context, item.id, attachment),
      ),
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute(
          builder: (_) => AttachmentViewerPage(
            itemId: item.id,
            attachments: item.attachments,
            initialIndex: index,
          ),
        ),
      ),
    );
  }
}
