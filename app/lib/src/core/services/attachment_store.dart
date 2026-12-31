import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:fc_native_video_thumbnail/fc_native_video_thumbnail.dart';
import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';
import 'package:pdfrx/pdfrx.dart';

import '../../rust_api.dart';
import '../utils/audio_wave.dart';
import '../utils/byte_lru.dart';
import '../utils/safe_file_name.dart';
import '../utils/svg.dart';
import '../utils/task_queue.dart';

/// Whether this attachment gets a thumbnail at all. Audio's is an
/// [AudioWave], not an image.
bool hasThumbnail(AttachmentView attachment) => switch (attachment.kind) {
  ItemKind.image || ItemKind.pdf => true,
  ItemKind.video || ItemKind.audio => !kIsWeb,
  _ => false,
};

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

  /// Decrypted temp files by `<folder>/<name>`, with how many callers hold
  /// each. Not by path: the separators in a path vary on Windows.
  final Map<String, int> _tempFileHolders = {};

  static String _fileName(String path) => File(path).uri.pathSegments.last;

  static String _tempFileKey(String path) {
    final segments = File(path).uri.pathSegments;
    return segments.length < 2
        ? segments.last
        : '${segments[segments.length - 2]}/${segments.last}';
  }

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
  /// Where each of the item's attachments can be fetched from, by blob id.
  Future<Map<String, AttachmentLocation>> locations(String itemId) async => {
    for (final view in await _handle().itemAttachmentLocations(id: itemId))
      view.blobId: view.location,
  };

  void forget(Iterable<AttachmentView> attachments) {
    for (final attachment in attachments) {
      final key = attachment.blobId;
      _attachments.remove(key);
      _thumbnails.remove(key);
      unawaited(
        _handle()
            .thumbnailDelete(blobId: attachment.blobId)
            .catchError((Object e) => debugPrint('forget: $e')),
      );
    }
  }

  Future<Uint8List?> bytes(String itemId, AttachmentView attachment) async {
    final key = attachment.blobId;
    final cached = _attachments[key];
    if (cached != null) return cached;
    final bytes = await _fetch(itemId, attachment);
    if (bytes != null) _attachments[key] = bytes;
    return bytes;
  }

  /// Not cached. If no nearby device and not the relay has it, this throws,
  /// after asking the other devices to upload it if [request].
  Future<Uint8List?> _fetch(
    String itemId,
    AttachmentView attachment, {
    bool request = true,
  }) async {
    try {
      return await _handle().itemGetAttachment(
        id: itemId,
        blobId: attachment.blobId,
        requestIfMissing: request,
      );
    } finally {
      onDownloadFinished(itemId);
    }
  }

  /// Decrypts the attachment into a file at [path], a chunk at a time. False
  /// if the item or attachment is gone. See [_fetch] for [request].
  Future<bool> writeTo(
    String itemId,
    AttachmentView attachment,
    String path, {
    bool request = true,
  }) async {
    try {
      return await _handle().itemAttachmentToFile(
        id: itemId,
        blobId: attachment.blobId,
        path: path,
        requestIfMissing: request,
      );
    } finally {
      onDownloadFinished(itemId);
    }
  }

  /// Generating thumbnails decrypts and decodes whole files, so a fast scroll
  /// mustn't start one per card at once.
  final TaskQueue _thumbnailJobs = TaskQueue(2);

  static const _thumbnailWidth = 400;

  /// From the cache, or generated in [_thumbnailJobs], which decrypts the
  /// whole attachment. Never asks another device to upload it: a thumbnail
  /// isn't worth pulling a large file to the relay. Null if it has none or can't make one, and, without
  /// generating, if [cancelled] by its turn.
  Future<Uint8List?> thumbnail(
    String itemId,
    AttachmentView attachment, {
    bool Function()? cancelled,
  }) async {
    if (!hasThumbnail(attachment)) return null;
    final cached = await _cachedThumbnail(attachment);
    if (cached != null) return cached;
    return _thumbnailJobs.run<Uint8List?>(() async {
      final bytes = switch (attachment.kind) {
        ItemKind.image => await _imageThumbnail(itemId, attachment),
        ItemKind.video => await _videoThumbnail(itemId, attachment),
        ItemKind.audio => await _audioWave(itemId, attachment),
        _ => await _pdfThumbnail(itemId, attachment),
      };
      if (bytes != null) await _cacheThumbnail(attachment, bytes);
      return bytes;
    }, cancelled: cancelled);
  }

  Future<Uint8List?> _cachedThumbnail(AttachmentView attachment) async {
    final key = attachment.blobId;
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

  Future<void> _cacheThumbnail(
    AttachmentView attachment,
    Uint8List bytes,
  ) async {
    _thumbnails[attachment.blobId] = bytes;
    try {
      await _handle().thumbnailPut(blobId: attachment.blobId, thumbnail: bytes);
    } catch (e) {
      debugPrint('cacheThumbnail: $e');
    }
  }

  Future<Uint8List?> _imageThumbnail(
    String itemId,
    AttachmentView attachment,
  ) async {
    final full =
        _attachments[attachment.blobId] ??
        await _fetch(itemId, attachment, request: false);
    if (full == null) return null;
    if (!isSvg(attachment.mimeType)) return _downscale(full, _thumbnailWidth);
    final image = await rasterizeSvg(full, _thumbnailWidth);
    try {
      return await _encodeThumbnail(image);
    } finally {
      image.dispose();
    }
  }

  /// Null for a corrupt or password-protected PDF.
  Future<Uint8List?> _pdfThumbnail(
    String itemId,
    AttachmentView attachment,
  ) async {
    final path = await tempFilePath(itemId, attachment, request: false);
    if (path == null) return null;
    PdfDocument? document;
    try {
      document = await PdfDocument.openFile(path);
      if (document.pages.isEmpty) return null;
      final page = document.pages.first;
      const width = _thumbnailWidth * 1.0;
      final rendered = await page.render(
        fullWidth: width,
        fullHeight: width * page.height / page.width,
        backgroundColor: 0xFFFFFFFF,
      );
      if (rendered == null) return null;
      final image = await rendered.createImage();
      rendered.dispose();
      try {
        return await _encodeThumbnail(image);
      } finally {
        image.dispose();
      }
    } catch (_) {
      return null;
    } finally {
      await document?.dispose();
      releaseTempFile(path);
    }
  }

  /// Decrypts the whole video, since the protocol can't fetch a partial slice.
  /// Bars in an audio card's waveform.
  static const _waveBars = 48;

  /// An encoded [AudioWave]. Kept even without bars, e.g. for Opus, which
  /// can't be decoded, so the duration shows and it isn't retried.
  Future<Uint8List?> _audioWave(
    String itemId,
    AttachmentView attachment,
  ) async {
    final path = await tempFilePath(itemId, attachment, request: false);
    if (path == null) return null;
    try {
      final summary = await audioSummary(path: path, bars: _waveBars);
      final ms = summary.durationMs;
      return AudioWave(
        duration: ms == null ? null : Duration(milliseconds: ms),
        peaks: summary.peaks,
      ).encode();
    } on ApiError catch (e) {
      // Unreadable, so it shows as plain audio rather than retrying.
      debugPrint('audioWave: ${e.message}');
      return AudioWave(duration: null, peaks: Uint8List(0)).encode();
    } finally {
      releaseTempFile(path);
    }
  }

  Future<Uint8List?> _videoThumbnail(
    String itemId,
    AttachmentView attachment,
  ) async {
    final path = await tempFilePath(itemId, attachment, request: false);
    if (path == null) return null;
    try {
      final frame = await FcNativeVideoThumbnail().saveThumbnailToBytes(
        srcFile: path,
        width: _thumbnailWidth,
        height: _thumbnailWidth,
        quality: 60,
      );
      // Linux returns a PNG.
      return frame != null && Platform.isLinux
          ? await _downscale(frame, _thumbnailWidth)
          : frame;
    } finally {
      releaseTempFile(path);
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
      return await _encodeThumbnail(frame.image);
    } finally {
      frame.image.dispose();
    }
  }

  /// WebP, encoded in Rust: dart:ui only writes PNG, which is ~17x larger.
  static Future<Uint8List> _encodeThumbnail(ui.Image image) async {
    final rgba = await image.toByteData(
      format: ui.ImageByteFormat.rawStraightRgba,
    );
    return thumbnailEncodeWebp(
      rgba: rgba!.buffer.asUint8List(),
      width: image.width,
      height: image.height,
    );
  }

  /// Named after the original file, in a folder per blob so the name stays
  /// plain. Plaintext on disk: callers must pass the
  /// path to [releaseTempFile]. The bytes aren't kept in memory, since the
  /// file already holds them. See [_fetch] for [request].
  Future<String?> tempFilePath(
    String itemId,
    AttachmentView attachment, {
    bool request = true,
  }) async {
    final sep = Platform.pathSeparator;
    final folder = '$_tempFilePrefix${safeFileName(attachment.blobId)}';
    final dir = Directory('${(await getTemporaryDirectory()).path}$sep$folder');
    final file = File('${dir.path}$sep${safeFileName(attachment.name)}');
    // Held before writing, so a concurrent release can't delete it mid-write.
    _tempFileHolders.update(
      _tempFileKey(file.path),
      (n) => n + 1,
      ifAbsent: () => 1,
    );
    try {
      await dir.create();
      if (await file.exists() && await file.length() == attachment.sizeBytes) {
        return file.path;
      }
      // Rust decrypts straight into it, a chunk at a time, so a large one
      // isn't held in memory.
      if (!await writeTo(itemId, attachment, file.path, request: request)) {
        releaseTempFile(file.path);
        return null;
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
    final key = _tempFileKey(path);
    final count = _tempFileHolders[key];
    if (count == null || count <= 0) {
      _tempFileHolders.remove(key);
      return;
    }
    final holders = count - 1;
    if (holders > 0) {
      _tempFileHolders[key] = holders;
      return;
    }
    _tempFileHolders.remove(key);
    final file = File(path);
    final folder = key.contains('/')
        ? key.substring(0, key.indexOf('/') + 1)
        : null;
    try {
      file.deleteSync();
      // Kept while another name for the same blob is held in it.
      if (folder != null &&
          !_tempFileHolders.keys.any((k) => k.startsWith(folder))) {
        file.parent.deleteSync();
      }
    } catch (_) {
      // Best-effort.
    }
  }

  Future<void> purgeTempFiles() async {
    try {
      final dir = await getTemporaryDirectory();
      await for (final entity in dir.list()) {
        final name = _fileName(entity.path);
        if (!name.startsWith(_tempFilePrefix)) continue;
        if (entity is Directory) {
          if (!_tempFileHolders.keys.any((k) => k.startsWith('$name/'))) {
            await entity.delete(recursive: true);
          }
        } else if (entity is File) {
          // Older versions kept them flat in the temp folder.
          await entity.delete();
        }
      }
    } catch (e) {
      debugPrint('purgeTempFiles: $e');
    }
  }
}
