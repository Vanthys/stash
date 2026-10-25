// Opt-in: fetching a preview contacts the link's host directly from the device.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

class LinkPreview {
  final String? title;
  final String? description;
  final Uri? imageUrl;
  final Uri? faviconUrl;

  const LinkPreview({
    this.title,
    this.description,
    this.imageUrl,
    this.faviconUrl,
  });

  /// Ignores `faviconUrl`, which is always populated with a guess.
  bool get isEmpty => title == null && description == null && imageUrl == null;
}

// Sites like Reddit allowlist known preview fetchers by User-Agent and serve
// them the server-rendered page instead of a bot check.
const _userAgent = 'WhatsApp/2.24.20.78 A';

/// Never throws. Any failure yields null.
Future<LinkPreview?> fetchLinkPreview(Uri uri) async {
  try {
    final response = await http
        .get(
          uri,
          headers: {
            'User-Agent': _userAgent,
            'Accept': 'text/html,application/xhtml+xml,*/*',
          },
        )
        .timeout(const Duration(seconds: 6));
    if (response.statusCode < 200 || response.statusCode >= 300) return null;
    // Without Content-Length a huge body isn't caught. Acceptable here.
    final contentLength = int.tryParse(
      response.headers['content-length'] ?? '',
    );
    if (contentLength != null && contentLength > 3 * 1024 * 1024) return null;

    final html = utf8.decode(response.bodyBytes, allowMalformed: true);
    final meta = _scrapeMetaTags(html);
    final title = meta['og:title'] ?? _scrapeTitleTag(html);
    final description = meta['og:description'];
    final rawImage = meta['og:image'];
    // Some sites emit a relative og:image.
    final parsedImage = rawImage == null ? null : Uri.tryParse(rawImage);
    final imageUrl = parsedImage == null ? null : uri.resolveUri(parsedImage);

    final preview = LinkPreview(
      title: title,
      description: description,
      imageUrl: imageUrl,
      faviconUrl: _scrapeFaviconUrl(html, uri),
    );
    return preview.isEmpty ? null : preview;
  } catch (e) {
    debugPrint('fetchLinkPreview($uri): $e');
    return null;
  }
}

/// Maps `og:` property/name to content, in any attribute order.
Map<String, String> _scrapeMetaTags(String html) {
  final result = <String, String>{};
  for (final tagMatch in RegExp(
    r'<meta\b([^>]*)>',
    caseSensitive: false,
  ).allMatches(html)) {
    final attrs = <String, String>{};
    for (final attrMatch in RegExp(
      r'([\w:-]+)\s*=\s*"([^"]*)"',
    ).allMatches(tagMatch.group(1)!)) {
      attrs[attrMatch.group(1)!.toLowerCase()] = attrMatch.group(2)!;
    }
    final key = attrs['property'] ?? attrs['name'];
    final content = attrs['content'];
    if (key != null && content != null && key.startsWith('og:')) {
      result[key] = _unescapeHtml(content);
    }
  }
  return result;
}

/// Prefers rel="icon", falls back to guessing `/favicon.ico`.
Uri? _scrapeFaviconUrl(String html, Uri pageUri) {
  String? bestHref;
  for (final tagMatch in RegExp(
    r'<link\b([^>]*)>',
    caseSensitive: false,
  ).allMatches(html)) {
    final attrs = <String, String>{};
    for (final attrMatch in RegExp(
      r'([\w:-]+)\s*=\s*"([^"]*)"',
    ).allMatches(tagMatch.group(1)!)) {
      attrs[attrMatch.group(1)!.toLowerCase()] = attrMatch.group(2)!;
    }
    final rel = attrs['rel']?.toLowerCase();
    final href = attrs['href'];
    if (rel == null || href == null || !rel.contains('icon')) continue;
    bestHref = href;
    if (rel == 'icon' || rel == 'shortcut icon') break;
  }
  final resolved = bestHref == null ? null : Uri.tryParse(bestHref);
  if (resolved != null) return pageUri.resolveUri(resolved);
  return pageUri.replace(path: '/favicon.ico', query: '', fragment: '');
}

String? _scrapeTitleTag(String html) {
  final match = RegExp(
    r'<title[^>]*>([\s\S]*?)</title>',
    caseSensitive: false,
  ).firstMatch(html);
  final title = match?.group(1)?.trim();
  return title == null || title.isEmpty ? null : _unescapeHtml(title);
}

String _unescapeHtml(String s) => s
    .replaceAll('&amp;', '&')
    .replaceAll('&lt;', '<')
    .replaceAll('&gt;', '>')
    .replaceAll('&quot;', '"')
    .replaceAll('&#39;', "'");

/// Failed fetches are cached too, with a shorter TTL, so blocking sites
/// aren't retried on every scroll.
class LinkPreviewService extends ChangeNotifier {
  static const _enabledKey = 'stash.link_previews_enabled';
  static const _positiveTtl = Duration(days: 7);
  static const _negativeTtl = Duration(hours: 6);

  bool enabled = false;

  Directory? _cacheDir;
  final Map<String, Future<LinkPreview?>> _memory = {};

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    enabled = prefs.getBool(_enabledKey) ?? false;
    final base = await getApplicationCacheDirectory();
    final dir = Directory('${base.path}/link_previews');
    if (!await dir.exists()) await dir.create(recursive: true);
    _cacheDir = dir;
    notifyListeners();
  }

  Future<void> setEnabled(bool value) async {
    if (value == enabled) return;
    enabled = value;
    notifyListeners();
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_enabledKey, value);
  }

  /// Doesn't check [enabled]. Callers must.
  Future<LinkPreview?> preview(Uri uri) =>
      _memory.putIfAbsent(uri.toString(), () => _previewViaDisk(uri));

  Future<LinkPreview?> _previewViaDisk(Uri uri) async {
    final file = _diskFile(uri);
    if (file != null) {
      final cached = await _readDiskCache(file);
      if (cached != null) return cached.preview;
    }
    final preview = await fetchLinkPreview(uri);
    if (file != null) unawaited(_writeDiskCache(file, preview));
    return preview;
  }

  /// Null means refetch. A null `.preview` is a fresh negative hit.
  Future<({LinkPreview? preview})?> _readDiskCache(File file) async {
    try {
      if (!await file.exists()) return null;
      final json =
          jsonDecode(await file.readAsString()) as Map<String, dynamic>;
      final fetchedAt = DateTime.fromMillisecondsSinceEpoch(
        json['fetchedAtMs'] as int,
      );
      final ok = json['ok'] as bool;
      if (DateTime.now().difference(fetchedAt) >=
          (ok ? _positiveTtl : _negativeTtl)) {
        return null;
      }
      if (!ok) return (preview: null);
      return (
        preview: LinkPreview(
          title: json['title'] as String?,
          description: json['description'] as String?,
          imageUrl: (json['imageUrl'] as String?) == null
              ? null
              : Uri.tryParse(json['imageUrl'] as String),
          faviconUrl: (json['faviconUrl'] as String?) == null
              ? null
              : Uri.tryParse(json['faviconUrl'] as String),
        ),
      );
    } catch (e) {
      debugPrint('LinkPreviewService: bad cache entry at ${file.path}: $e');
      return null;
    }
  }

  Future<void> _writeDiskCache(File file, LinkPreview? preview) async {
    try {
      await file.writeAsString(
        jsonEncode({
          'ok': preview != null,
          'fetchedAtMs': DateTime.now().millisecondsSinceEpoch,
          'title': preview?.title,
          'description': preview?.description,
          'imageUrl': preview?.imageUrl?.toString(),
          'faviconUrl': preview?.faviconUrl?.toString(),
        }),
      );
    } catch (e) {
      debugPrint(
        'LinkPreviewService: failed to write cache for ${file.path}: $e',
      );
    }
  }

  File? _diskFile(Uri uri) {
    final dir = _cacheDir;
    if (dir == null) return null;
    return File('${dir.path}/${_cacheKeyFor(uri)}.json');
  }
}

/// FNV-1a, because `String.hashCode` isn't stable across SDK versions.
String _cacheKeyFor(Uri uri) {
  const fnvOffsetBasis = 0xcbf29ce484222325;
  const fnvPrime = 0x100000001b3;
  var hash = fnvOffsetBasis;
  for (final byte in utf8.encode(uri.toString())) {
    hash = (hash ^ byte) & 0xFFFFFFFFFFFFFFFF;
    hash = (hash * fnvPrime) & 0xFFFFFFFFFFFFFFFF;
  }
  return (hash & 0x7FFFFFFFFFFFFFFF).toRadixString(16).padLeft(16, '0');
}
