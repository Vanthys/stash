import 'package:material_ui/material_ui.dart';

import '../../rust_api.dart';

/// Icons are outlined across the app. Filled ones mean something: that a group
/// is pinned, or that a video or a sound plays.
extension ItemKindUi on ItemKind {
  IconData get icon => switch (this) {
    ItemKind.link => Icons.link,
    ItemKind.image => Icons.image_outlined,
    ItemKind.video => Icons.videocam_outlined,
    ItemKind.audio => Icons.audiotrack_outlined,
    ItemKind.pdf => Icons.picture_as_pdf_outlined,
    ItemKind.file => Icons.insert_drive_file_outlined,
    ItemKind.text => Icons.notes,
  };

  /// Plural, for filters and sections.
  String get label => switch (this) {
    ItemKind.text => 'Notes',
    ItemKind.link => 'Links',
    ItemKind.image => 'Images',
    ItemKind.video => 'Videos',
    ItemKind.audio => 'Audio',
    ItemKind.pdf => 'PDFs',
    ItemKind.file => 'Files',
  };
}
