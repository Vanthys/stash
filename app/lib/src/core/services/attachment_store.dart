import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

import '../../rust_api.dart';
import '../utils/byte_lru.dart';
import '../utils/item_ids.dart';
import '../utils/task_queue.dart';

/// Decrypted attachments, their thumbnails, and the temp files for APIs that
/// need a path. Keyed by blob id; downloads report progress per item.
class AttachmentStore {
  AttachmentStore(this._handle, {required this.onDownloadFinished});

  final StashHandle Function() _handle;

  /// Downloads get no ItemUpsert, so nothing else clears their progress.
  /// Called with the item's key.
  final void Function(String itemKey) onDownloadFinished;

  /// Decrypted attachment bytes by blob id, for reopening a viewer. Thumbnails
  /// and temp files don't go through it.
  final ByteLru _attachments = ByteLru(64 << 20);

  /// Also persisted, encrypted, by Rust, since Android readily kills backgrounded apps.
  final ByteLru _thumbnails = ByteLru(16 << 20);

  static const _tempFilePrefix = 'stash_attachment_';

  /// Decrypted temp files by path, with how many callers hold each.
  final Map<String, int> _tempFileHolders = {};

  /// Removes the plaintext thumbnail cache older versions kept.
  Future<void> init() async {
    try {
      final legacy = Directory(
        '${(await getApplicationCacheDirectory()).path}/thumbnails',
      );
      if (await legacy.exists()) await legacy.delete(recursive: true);
    } catch (e) {
      debugPrint('AttachmentStore.init: $e');
    }
  }

  /// Thumbnails on disk stay.
  void clearMemory() {
    _attachments.clear();
    _thumbnails.clear();
  }

  /// For a removed item's attachments.
  void forget(Iterable<AttachmentView> attachments) {
    for (final attachment in attachments) {
      final key = idKey(attachment.blobId);
      _attachments.remove(key);
      _thumbnails.remove(key);
      unawaited(
        _handle()
            .thumbnailDelete(blobId: attachment.blobId)
            .catchError((Object e) => debugPrint('forget: $e')),
      );
    }
  }

  Future<Uint8List?> bytes(Uint8List itemId, AttachmentView attachment) async {
    final key = idKey(attachment.blobId);
    final cached = _attachments[key];
    if (cached != null) return cached;
    final bytes = await _fetch(itemId, attachment);
    if (bytes != null) _attachments[key] = bytes;
    return bytes;
  }

  /// Not cached.
  Future<Uint8List?> _fetch(Uint8List itemId, AttachmentView attachment) async {
    try {
      return await _handle().itemGetAttachment(
        id: itemId,
        blobId: attachment.blobId,
      );
    } finally {
      onDownloadFinished(idKey(itemId));
    }
  }

  /// Generating thumbnails decrypts and decodes whole files, so a fast scroll
  /// mustn't start one per card at once.
  final TaskQueue thumbnailJobs = TaskQueue(2);

  /// For images. A cache miss still decrypts the full attachment, in
  /// [thumbnailJobs]. Null, without generating, if [cancelled] by then.
  Future<Uint8List?> imageThumbnail(
    Uint8List itemId,
    AttachmentView attachment, {
    int maxDimension = 400,
    bool Function()? cancelled,
  }) async {
    final cached = await cachedThumbnail(attachment);
    if (cached != null) return cached;
    return thumbnailJobs.run<Uint8List?>(() async {
      final full =
          _attachments[idKey(attachment.blobId)] ??
          await _fetch(itemId, attachment);
      if (full == null) return null;
      final thumb = await _downscale(full, maxDimension);
      await cacheThumbnail(attachment, thumb);
      return thumb;
    }, cancelled: cancelled);
  }

  /// Doesn't generate a thumbnail on a miss.
  Future<Uint8List?> cachedThumbnail(AttachmentView attachment) async {
    final key = idKey(attachment.blobId);
    final mem = _thumbnails[key];
    if (mem != null) return mem;
    try {
      final stored = await _handle().thumbnailGet(blobId: attachment.blobId);
      if (stored != null) _thumbnails[key] = stored;
      return stored;
    } catch (e) {
      // Unreadable counts as a miss, so it gets regenerated.
      debugPrint('cachedThumbnail: $e');
      return null;
    }
  }

  Future<void> cacheThumbnail(
    AttachmentView attachment,
    Uint8List bytes,
  ) async {
    _thumbnails[idKey(attachment.blobId)] = bytes;
    try {
      await _handle().thumbnailPut(blobId: attachment.blobId, thumbnail: bytes);
    } catch (e) {
      debugPrint('cacheThumbnail: $e');
    }
  }

  static Future<Uint8List> _downscale(Uint8List bytes, int maxDimension) async {
    // Width only, to keep the aspect ratio.
    final codec = await ui.instantiateImageCodec(
      bytes,
      targetWidth: maxDimension,
      allowUpscaling: false,
    );
    final frame = await codec.getNextFrame();
    try {
      return await encodeThumbnail(frame.image);
    } finally {
      frame.image.dispose();
    }
  }

  /// WebP, encoded in Rust: dart:ui only writes PNG, which is ~17x larger.
  static Future<Uint8List> encodeThumbnail(ui.Image image) async {
    final rgba = await image.toByteData(
      format: ui.ImageByteFormat.rawStraightRgba,
    );
    return thumbnailEncodeWebp(
      rgba: rgba!.buffer.asUint8List(),
      width: image.width,
      height: image.height,
    );
  }

  /// Named after the original file. Plaintext on disk: callers must pass the
  /// path to [releaseTempFile]. The bytes aren't kept in memory, since the
  /// file already holds them.
  Future<String?> tempFilePath(
    Uint8List itemId,
    AttachmentView attachment,
  ) async {
    final dir = await getTemporaryDirectory();
    final name = attachment.name.isNotEmpty ? attachment.name : 'attachment';
    final file = File(
      '${dir.path}/$_tempFilePrefix${idKey(attachment.blobId).replaceAll('/', '_')}_$name',
    );
    // Held before writing, so a concurrent release can't delete it mid-write.
    _tempFileHolders.update(file.path, (n) => n + 1, ifAbsent: () => 1);
    try {
      if (await file.exists() &&
          await file.length() == attachment.sizeBytes.toInt()) {
        return file.path;
      }
      final bytes =
          _attachments[idKey(attachment.blobId)] ??
          await _fetch(itemId, attachment);
      if (bytes == null) {
        releaseTempFile(file.path);
        return null;
      }
      await file.writeAsBytes(bytes, flush: true);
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
        if (entity is File &&
            name.startsWith(_tempFilePrefix) &&
            !_tempFileHolders.containsKey(entity.path)) {
          await entity.delete();
        }
      }
    } catch (e) {
      debugPrint('purgeTempFiles: $e');
    }
  }
}
