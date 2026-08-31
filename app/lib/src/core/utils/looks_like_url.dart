// Whether a string is "obviously a link" — used to auto-classify shared/typed
// text as a link item (see `StashService.addTextItem`) instead of a note,
// and to pick an icon for a pending share before it's even been added
// (`main.dart`'s `_PendingShareScreen`).
//
// Deliberately strict: requires an explicit http(s) scheme rather than
// guessing at bare domains like "example.com" — a false negative here just
// means something stays a plain note (harmless, reversible by re-adding as a
// link); a false positive would misclassify ordinary text that happens to
// contain a dot.
bool looksLikeUrl(String text) {
  final trimmed = text.trim();
  if (trimmed.isEmpty || trimmed.contains(RegExp(r'\s'))) return false;
  final uri = Uri.tryParse(trimmed);
  if (uri == null) return false;
  return (uri.scheme == 'http' || uri.scheme == 'https') && uri.host.isNotEmpty;
}
