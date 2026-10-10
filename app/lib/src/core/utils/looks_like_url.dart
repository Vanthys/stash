/// Requires an explicit http(s) scheme. Bare domains stay notes, since false
/// positives would misclassify ordinary text.
bool looksLikeUrl(String text) {
  final trimmed = text.trim();
  if (trimmed.isEmpty || trimmed.contains(RegExp(r'\s'))) return false;
  final uri = Uri.tryParse(trimmed);
  if (uri == null) return false;
  return (uri.scheme == 'http' || uri.scheme == 'https') && uri.host.isNotEmpty;
}

/// Trailing slashes are dropped because the client appends `/mailbox/...`.
/// Null means no relay.
String? normalizeRelayUrl(String? text) {
  final trimmed = text?.trim() ?? '';
  if (trimmed.isEmpty) return null;
  return trimmed.replaceAll(RegExp(r'/+$'), '');
}

/// Trimmed because stray whitespace derives a different token. Null means a
/// public relay.
String? normalizeRelayPassphrase(String? text) {
  final trimmed = text?.trim() ?? '';
  return trimmed.isEmpty ? null : trimmed;
}
