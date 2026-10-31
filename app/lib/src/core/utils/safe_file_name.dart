/// [name] as one file name valid on every platform: no path separators, no
/// `..`, none of the characters Windows refuses, and no trailing dots or
/// spaces. Peers pick attachment names, so a name must never reach outside
/// the directory it's written to.
String safeFileName(String name, {String fallback = 'attachment'}) {
  final safe = name
      .replaceAll(RegExp(r'[/\\:*?"<>|\x00-\x1F]'), '_')
      .replaceAll('..', '_')
      // Windows drops these from the end, so the file would differ from the name.
      .replaceAll(RegExp(r'[. ]+$'), '')
      .trim();
  return safe.isEmpty ? fallback : safe;
}
