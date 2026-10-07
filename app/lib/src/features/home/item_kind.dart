// What an `ItemView` actually is, for rendering purposes — computed from
// `contentType`/`hasAttachment`/`mimeType` rather than stored directly,
// since the engine only knows content-type strings, not "kind" as a concept.
import '../../rust/api.dart';

enum ItemKind { text, link, image, video, pdf, file }

ItemKind classify(ItemView item) {
  if (!item.hasAttachment) {
    return item.contentType == 'text/uri-list' ? ItemKind.link : ItemKind.text;
  }
  final mime = item.mimeType ?? '';
  if (mime.startsWith('image/')) return ItemKind.image;
  if (mime.startsWith('video/')) return ItemKind.video;
  // Attachments are named by `contentType` (the original file name), and the
  // recorded MIME type is only as good as whoever added the file, so a PDF
  // is recognized by either.
  if (mime == 'application/pdf' || item.contentType.toLowerCase().endsWith('.pdf')) return ItemKind.pdf;
  return ItemKind.file;
}
