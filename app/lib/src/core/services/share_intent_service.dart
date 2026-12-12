import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../utils/describe_error.dart';
import 'stash_service.dart';

/// A file shared into Stash, already copied into the app's cache.
class SharedFile {
  const SharedFile({required this.path, required this.name, this.mimeType});

  final String path;
  final String name;
  final String? mimeType;
}

/// One share from another app: becomes one item.
class Share {
  const Share({this.text, this.files = const [], this.dir});

  factory Share.fromChannel(Map<Object?, Object?> map) => Share(
    text: map['text'] as String?,
    files: [
      for (final file in (map['files'] as List<Object?>? ?? const []))
        if (file is Map<Object?, Object?>)
          SharedFile(
            path: file['path']! as String,
            name: file['name']! as String,
            mimeType: file['mimeType'] as String?,
          ),
    ],
    dir: map['dir'] as String?,
  );

  final String? text;
  final List<SharedFile> files;

  /// Where the files were copied to, deleted once they're saved.
  final String? dir;

  bool get isEmpty => (text == null || text!.isEmpty) && files.isEmpty;
}

/// Shares from other apps, received by `ShareReceiver.kt`. Android only.
class ShareIntentService {
  ShareIntentService(StashService stash)
    : this.withSaver(
        (text, files) => stash.items.addItem(text: text, files: files),
        supported: !kIsWeb && Platform.isAndroid,
      );

  /// For tests: saves through [save] instead of a stash.
  @visibleForTesting
  ShareIntentService.withSaver(
    this._save, {
    required bool supported,
    MethodChannel? channel,
  }) : _isSupported = supported,
       _channel = channel ?? const MethodChannel('stash/share');

  final Future<void> Function(String text, List<NewAttachment> files) _save;
  final bool _isSupported;
  final MethodChannel _channel;
  bool _started = false;
  bool _draining = false;
  bool _drainAgain = false;

  /// The share that started the app, without taking it. Safe before the
  /// stash is ready.
  Future<List<Share>> peekInitial() async {
    if (!_isSupported) return const [];
    try {
      return _decode(await _channel.invokeMethod<List<Object?>>('peek'));
    } on PlatformException catch (e) {
      debugPrint('ShareIntentService: peek failed: ${describeError(e)}');
      return const [];
    }
  }

  /// Call once `StashService.lifecycle == ready`. Idempotent.
  Future<void> start() async {
    if (_started || !_isSupported) return;
    _started = true;
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'available') await _drain();
    });
    await _drain();
  }

  /// Saves every share waiting on the Android side, one item each.
  Future<void> _drain() async {
    if (_draining) {
      _drainAgain = true;
      return;
    }
    _draining = true;
    try {
      do {
        _drainAgain = false;
        final List<Share> shares;
        try {
          shares = _decode(await _channel.invokeMethod<List<Object?>>('take'));
        } on PlatformException catch (e) {
          debugPrint('ShareIntentService: take failed: ${describeError(e)}');
          return;
        }
        for (final share in shares) {
          await _saveShare(share);
        }
      } while (_drainAgain);
    } finally {
      _draining = false;
    }
  }

  Future<void> _saveShare(Share share) async {
    if (share.isEmpty) return;
    try {
      await _save(share.text ?? '', [
        for (final file in share.files)
          NewAttachment.fromFile(
            name: file.name,
            mimeType: file.mimeType,
            readBytes: File(file.path).readAsBytes,
            path: file.path,
          ),
      ]);
    } catch (e) {
      debugPrint(
        'ShareIntentService: failed to add shared item: ${describeError(e)}',
      );
    } finally {
      // Saved into the stash by now, or failed: either way the copies go.
      if (share.dir case final dir?) {
        unawaited(
          _channel.invokeMethod<void>('release', dir).catchError((_) {}),
        );
      }
    }
  }

  static List<Share> _decode(List<Object?>? raw) => [
    for (final entry in raw ?? const <Object?>[])
      if (entry is Map<Object?, Object?>) Share.fromChannel(entry),
  ];

  void dispose() {
    if (_started) _channel.setMethodCallHandler(null);
    _started = false;
  }
}
