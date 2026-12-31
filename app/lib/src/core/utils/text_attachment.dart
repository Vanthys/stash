import 'dart:convert';
import 'dart:io';

/// Extensions read as text whatever the MIME type says, since platforms often
/// send source files as `application/octet-stream`.
const _textExtensions = {
  'txt',
  'md',
  'markdown',
  'log',
  'csv',
  'tsv',
  'json',
  'jsonl',
  'xml',
  'yaml',
  'yml',
  'toml',
  'ini',
  'cfg',
  'conf',
  'env',
  'sh',
  'bash',
  'zsh',
  'ps1',
  'bat',
  'py',
  'rs',
  'dart',
  'js',
  'mjs',
  'ts',
  'tsx',
  'jsx',
  'c',
  'h',
  'cc',
  'cpp',
  'hpp',
  'cs',
  'java',
  'kt',
  'kts',
  'go',
  'rb',
  'php',
  'swift',
  'lua',
  'sql',
  'html',
  'htm',
  'css',
  'scss',
  'gradle',
  'typ',
  'tex',
  'diff',
  'patch',
  'srt',
  'vtt',
};

const _textMimeTypes = {
  'application/json',
  'application/xml',
  'application/x-yaml',
  'application/toml',
  'application/x-sh',
  'application/javascript',
};

String? _extension(String name) {
  final dot = name.lastIndexOf('.');
  return dot < 0 ? null : name.substring(dot + 1).toLowerCase();
}

bool isTextAttachment(String mimeType, String name) =>
    mimeType.startsWith('text/') ||
    _textMimeTypes.contains(mimeType) ||
    _textExtensions.contains(_extension(name));

bool isMarkdownAttachment(String mimeType, String name) =>
    mimeType == 'text/markdown' ||
    const {'md', 'markdown'}.contains(_extension(name));

/// Enough to read, and to lay out without stalling.
const textPreviewLimit = 256 << 10;

/// The first [limit] bytes as text. Invalid UTF-8 becomes U+FFFD.
Future<({String text, bool cut})> readTextPreview(
  String path, {
  int limit = textPreviewLimit,
}) async {
  final file = await File(path).open();
  try {
    final bytes = await file.read(limit + 1);
    final cut = bytes.length > limit;
    var end = cut ? limit : bytes.length;
    // Not into the middle of a character.
    if (cut) {
      while (end > 0 && bytes[end] & 0xC0 == 0x80) {
        end--;
      }
    }
    return (
      text: utf8.decode(bytes.sublist(0, end), allowMalformed: true),
      cut: cut,
    );
  } finally {
    await file.close();
  }
}
