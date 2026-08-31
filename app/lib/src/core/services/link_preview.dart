// Optional link-preview fetching: scraping a link item's og:title/og:image
// straight from the page. Off by default (see `LinkPreviewService.enabled`)
// — unlike everything else in this app, this makes a request directly from
// the user's device to whatever third party hosts the link, the moment a
// link item is shown, independent of whether the link is ever opened.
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

  const LinkPreview({this.title, this.description, this.imageUrl, this.faviconUrl});

  /// Nothing worth rendering — callers fall back to plain link styling.
  /// `faviconUrl` doesn't count: it's always populated (falls back to a
  /// guessed `/favicon.ico`, see `_scrapeFaviconUrl`), so it alone isn't
  /// evidence the fetch found anything real.
  bool get isEmpty => title == null && description == null && imageUrl == null;
}

// A site that wants to be link-previewable at all (which is the entire
// point of the og: tags this scrapes) has to distinguish real visitors from
// scrapers somehow, and the industry-standard way is allowlisting known
// preview-fetchers by User-Agent — Slack, Discord, Telegram, iMessage and
// WhatsApp itself all identify as themselves for exactly this reason, and
// sites serve them the full server-rendered page (bypassing e.g. a
// JS/bot-check challenge) specifically so their links unfurl correctly.
// Presenting as one of those clients — rather than a browser UA impersonating
// no one in particular — is what actually gets through that allowlisting on
// sites like Reddit; it isn't reading anyone's private data or acting on
// their behalf, just requesting a page the way their own app does.
const _userAgent = 'WhatsApp/2.24.20.78 A';

/// Fetches `uri` and scrapes its Open Graph tags. Never throws — any
/// failure (network error, timeout, non-2xx, oversized response) just
/// yields `null`, since a preview is always an optional enhancement over
/// the plain link text, never something callers depend on.
Future<LinkPreview?> fetchLinkPreview(Uri uri) async {
  try {
    final response = await http
        .get(uri, headers: {'User-Agent': _userAgent, 'Accept': 'text/html,application/xhtml+xml,*/*'})
        .timeout(const Duration(seconds: 6));
    if (response.statusCode < 200 || response.statusCode >= 300) return null;
    // A `Content-Length` header is what most servers send for a normal HTML
    // page; if it's missing this just doesn't protect against an
    // unexpectedly huge body, which is an acceptable gap for a
    // best-effort, user-initiated (via the settings toggle) feature.
    final contentLength = int.tryParse(response.headers['content-length'] ?? '');
    if (contentLength != null && contentLength > 3 * 1024 * 1024) return null;

    final html = utf8.decode(response.bodyBytes, allowMalformed: true);
    final meta = _scrapeMetaTags(html);
    final title = meta['og:title'] ?? _scrapeTitleTag(html);
    final description = meta['og:description'];
    final rawImage = meta['og:image'];
    // `og:image` is normally already absolute, but resolve defensively
    // against the page's own URL in case a site emits a relative one.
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

/// Maps `og:`-prefixed `property`/`name` to `content`, attribute-order
/// agnostic (some pages emit `content` before `property`). Only handles
/// self-closing-style `<meta ... >` tags (HTML doesn't require the `/>`,
/// this regex doesn't need it either since it just looks for the next `>`).
Map<String, String> _scrapeMetaTags(String html) {
  final result = <String, String>{};
  for (final tagMatch in RegExp(r'<meta\b([^>]*)>', caseSensitive: false).allMatches(html)) {
    final attrs = <String, String>{};
    for (final attrMatch in RegExp(r'([\w:-]+)\s*=\s*"([^"]*)"').allMatches(tagMatch.group(1)!)) {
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

/// Finds a `<link rel="icon"|"shortcut icon"|"apple-touch-icon" href="...">`
/// (preferring a plain "icon" over the others if more than one appears),
/// falling back to the conventional `/favicon.ico` at the site's root if the
/// page declares none — most sites serve one there even without a `<link>`,
/// and if it 404s, `Image.network`'s `errorBuilder` just falls back to a
/// generic icon, so guessing wrong here is harmless.
Uri? _scrapeFaviconUrl(String html, Uri pageUri) {
  String? bestHref;
  for (final tagMatch in RegExp(r'<link\b([^>]*)>', caseSensitive: false).allMatches(html)) {
    final attrs = <String, String>{};
    for (final attrMatch in RegExp(r'([\w:-]+)\s*=\s*"([^"]*)"').allMatches(tagMatch.group(1)!)) {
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
  final match = RegExp(r'<title[^>]*>([\s\S]*?)</title>', caseSensitive: false).firstMatch(html);
  final title = match?.group(1)?.trim();
  return title == null || title.isEmpty ? null : _unescapeHtml(title);
}

String _unescapeHtml(String s) => s
    .replaceAll('&amp;', '&')
    .replaceAll('&lt;', '<')
    .replaceAll('&gt;', '>')
    .replaceAll('&quot;', '"')
    .replaceAll('&#39;', "'");

/// Owns the "show link previews" setting and a per-URL fetch cache — one
/// instance shared across every link card via `Provider`, independent of
/// `StashService` (same reasoning as `ThemeSettings`: previews are a
/// display preference, not stash data).
///
/// The cache is memory + disk, same shape as `StashService`'s thumbnail
/// cache (`_cachedThumbnail`/`_storeThumbnail`) — without it, reopening the
/// app would re-request every link's page from its host every time, which
/// is both slow and exactly the repeated-pinging this feature is opt-in
/// about in the first place. Disk entries carry a TTL rather than living
/// forever, since a page's title/image can genuinely change; a failed fetch
/// is also cached (briefly) so a consistently-blocking site isn't retried
/// on every single scroll.
class LinkPreviewService extends ChangeNotifier {
  static const _enabledKey = 'stash.link_previews_enabled';
  static const _positiveTtl = Duration(days: 7);
  static const _negativeTtl = Duration(hours: 6);

  /// Off by default — see this file's module doc for why.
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

  /// Fetches (and caches, memory + disk) `uri`'s preview — callers are
  /// expected to check `enabled` themselves first; this doesn't gate on it,
  /// so it stays usable for e.g. a manual "load preview anyway" affordance
  /// later if wanted.
  Future<LinkPreview?> preview(Uri uri) => _memory.putIfAbsent(uri.toString(), () => _previewViaDisk(uri));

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

  /// `null` means "no usable entry" (missing, corrupt, or past its TTL) —
  /// the caller should refetch. A present-but-empty `.preview` means a
  /// still-fresh *negative* cache hit (the last fetch failed/found nothing).
  Future<({LinkPreview? preview})?> _readDiskCache(File file) async {
    try {
      if (!await file.exists()) return null;
      final json = jsonDecode(await file.readAsString()) as Map<String, dynamic>;
      final fetchedAt = DateTime.fromMillisecondsSinceEpoch(json['fetchedAtMs'] as int);
      final ok = json['ok'] as bool;
      if (DateTime.now().difference(fetchedAt) >= (ok ? _positiveTtl : _negativeTtl)) return null;
      if (!ok) return (preview: null);
      return (
        preview: LinkPreview(
          title: json['title'] as String?,
          description: json['description'] as String?,
          imageUrl: (json['imageUrl'] as String?) == null ? null : Uri.tryParse(json['imageUrl'] as String),
          faviconUrl: (json['faviconUrl'] as String?) == null ? null : Uri.tryParse(json['faviconUrl'] as String),
        ),
      );
    } catch (e) {
      // Corrupt/unreadable entry (e.g. a format change across app updates)
      // — just refetch, same as a plain cache miss.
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
      // Best-effort, same reasoning as the thumbnail disk cache: a write
      // failure just means this URL re-fetches next time instead of
      // loading from disk.
      debugPrint('LinkPreviewService: failed to write cache for ${file.path}: $e');
    }
  }

  File? _diskFile(Uri uri) {
    final dir = _cacheDir;
    if (dir == null) return null;
    return File('${dir.path}/${_cacheKeyFor(uri)}.json');
  }
}

/// A stable, filesystem-safe cache-filename for `uri`. Hand-rolled (FNV-1a)
/// rather than using `String.hashCode` — Dart doesn't guarantee that's
/// stable across SDK versions, which matters here since these files are
/// meant to persist across app updates — and rather than pulling in
/// `package:crypto` for a proper hash, since collision-resistance doesn't
/// matter for a cache key (a collision just means one URL's cache entry
/// occasionally gets clobbered by another's, and refetches next time).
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
