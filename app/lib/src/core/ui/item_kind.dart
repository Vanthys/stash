import 'package:material_ui/material_ui.dart';

import '../../rust_api.dart';

extension ItemKindUi on ItemKind {
  IconData get icon => switch (this) {
    ItemKind.link => Icons.link,
    ItemKind.image => Icons.image_outlined,
    ItemKind.video => Icons.videocam_outlined,
    ItemKind.audio => Icons.audiotrack_outlined,
    ItemKind.pdf => Icons.picture_as_pdf_outlined,
    ItemKind.file => Icons.attach_file,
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
