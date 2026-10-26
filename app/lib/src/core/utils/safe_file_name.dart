/// [name] as one file name valid on every platform: no path separators, no
/// `..`, and none of the characters Windows refuses. Peers pick attachment
/// names, so a name must never reach outside the directory it's written to.
String safeFileName(String name, {String fallback = 'attachment'}) {
  final safe = name
      .replaceAll(RegExp(r'[/\\:*?"<>|\x00-\x1F]'), '_')
      .replaceAll('..', '_');
  return safe.isEmpty ? fallback : safe;
}
