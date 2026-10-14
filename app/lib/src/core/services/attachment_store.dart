import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import '../../rust_api.dart';
import '../utils/item_ids.dart';

/// Decrypted attachments, their thumbnails, and the temp files for APIs that
/// need a path.
class AttachmentStore {
  AttachmentStore(this._handle, {required this.onDownloadFinished});

  final StashHandle Function() _handle;

  /// Downloads get no ItemUpsert, so nothing else clears their progress.
  final void Function(String key) onDownloadFinished;

  /// Decrypted attachment bytes by item id. Unbounded.
  final Map<String, Uint8List> _attachments = {};

  /// Also persisted to disk, since Android readily kills backgrounded apps.
  final Map<String, Uint8List> _thumbnails = {};
  Directory? _thumbnailDir;

  static const _tempFilePrefix = 'stash_attachment_';

  /// Decrypted temp files by path, with how many callers hold each.
  final Map<String, int> _tempFileHolders = {};

  Future<void> init() async {
    final base = await getApplicationCacheDirectory();
    final dir = Directory('${base.path}/thumbnails');
    if (!await dir.exists()) await dir.create(recursive: true);
    _thumbnailDir = dir;
  }

  /// Thumbnails on disk stay.
  void clearMemory() {
    _attachments.clear();
    _thumbnails.clear();
  }

  /// For a removed item.
  void forget(Uint8List id) {
    final key = idKey(id);
    _attachments.remove(key);
    _thumbnails.remove(key);
    unawaited(_deleteThumbnailFile(key));
  }

  Future<Uint8List?> bytes(Uint8List id) async {
    final key = idKey(id);
    final cached = _attachments[key];
    if (cached != null) return cached;
    try {
      final bytes = await _handle().itemGetAttachment(id: id);
      if (bytes != null) _attachments[key] = bytes;
      return bytes;
    } finally {
      onDownloadFinished(key);
    }
  }

  /// A cache miss still decrypts the full attachment.
  Future<Uint8List?> thumbnail(Uint8List id, {int maxDimension = 400}) async {
    final key = idKey(id);
    final cached = await _cachedThumbnail(key);
    if (cached != null) return cached;
    final full = await bytes(id);
    if (full == null) return null;
    final thumb = await _downscale(full, maxDimension);
    await _storeThumbnail(key, thumb);
    return thumb;
  }

  /// Doesn't generate a thumbnail on a miss.
  Future<Uint8List?> cachedThumbnail(Uint8List id) => _cachedThumbnail(idKey(id));

  Future<void> cacheThumbnail(Uint8List id, Uint8List bytes) => _storeThumbnail(idKey(id), bytes);

  Future<Uint8List?> _cachedThumbnail(String key) async {
    final mem = _thumbnails[key];
    if (mem != null) return mem;
    final file = _thumbnailFile(key);
    if (file == null || !await file.exists()) return null;
    final bytes = await file.readAsBytes();
    _thumbnails[key] = bytes;
    return bytes;
  }

  Future<void> _storeThumbnail(String key, Uint8List bytes) async {
    _thumbnails[key] = bytes;
    final file = _thumbnailFile(key);
    if (file == null) return;
    try {
      await file.writeAsBytes(bytes, flush: true);
    } catch (_) {
      // Best-effort.
    }
  }

  Future<void> _deleteThumbnailFile(String key) async {
    final file = _thumbnailFile(key);
    if (file == null) return;
    try {
      if (await file.exists()) await file.delete();
    } catch (_) {
      // Best-effort.
    }
  }

  File? _thumbnailFile(String key) {
    final dir = _thumbnailDir;
    if (dir == null) return null;
    return File('${dir.path}/${key.replaceAll('/', '_')}.bin');
  }

  static Future<Uint8List> _downscale(Uint8List bytes, int maxDimension) async {
    // Width only, to keep the aspect ratio.
    final codec = await ui.instantiateImageCodec(bytes, targetWidth: maxDimension, allowUpscaling: false);
    final frame = await codec.getNextFrame();
    try {
      return await encodeThumbnail(frame.image);
    } finally {
      frame.image.dispose();
    }
  }

  /// WebP, encoded in Rust: dart:ui only writes PNG, which is ~17x larger.
  static Future<Uint8List> encodeThumbnail(ui.Image image) async {
    final rgba = await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
    return thumbnailEncodeWebp(rgba: rgba!.buffer.asUint8List(), width: image.width, height: image.height);
  }

  /// `contentType` holds the original file name. Plaintext on disk: callers
  /// must pass the path to [releaseTempFile].
  Future<String?> tempFilePath(ItemView item) async {
    final bytes = await this.bytes(item.id);
    if (bytes == null) return null;
    final dir = await getTemporaryDirectory();
    final name = item.contentType.isNotEmpty ? item.contentType : 'attachment';
    final file = File('${dir.path}/$_tempFilePrefix${idKey(item.id).replaceAll('/', '_')}_$name');
    // Held before writing, so a concurrent release can't delete it mid-write.
    _tempFileHolders.update(file.path, (n) => n + 1, ifAbsent: () => 1);
    try {
      if (!await file.exists() || await file.length() != bytes.length) {
        await file.writeAsBytes(bytes, flush: true);
      }
    } catch (_) {
      releaseTempFile(file.path);
      rethrow;
    }
    return file.path;
  }

  /// Deletes the file once nothing holds it. Sync, so a new holder can't see
  /// it half-deleted. Leftovers (e.g. still open on Windows) go at next start.
  void releaseTempFile(String path) {
    final holders = (_tempFileHolders[path] ?? 1) - 1;
    if (holders > 0) {
      _tempFileHolders[path] = holders;
      return;
    }
    _tempFileHolders.remove(path);
    try {
      File(path).deleteSync();
    } catch (_) {
      // Best-effort.
    }
  }

  Future<void> purgeTempFiles() async {
    try {
      final dir = await getTemporaryDirectory();
      await for (final entity in dir.list()) {
        final name = entity.uri.pathSegments.last;
        if (entity is File && name.startsWith(_tempFilePrefix) && !_tempFileHolders.containsKey(entity.path)) {
          await entity.delete();
        }
      }
    } catch (e) {
      debugPrint('purgeTempFiles: $e');
    }
  }
}
