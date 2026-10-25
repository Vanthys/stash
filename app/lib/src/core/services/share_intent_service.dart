import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:receive_sharing_intent/receive_sharing_intent.dart';

import '../utils/describe_error.dart';
import 'stash_service.dart';

class ShareIntentService {
  final StashService _stash;
  StreamSubscription<List<SharedMediaFile>>? _sub;

  List<SharedMediaFile>? _peekedInitial;

  ShareIntentService(this._stash);

  /// The plugin throws `MissingPluginException` elsewhere.
  bool get _isSupported => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

  /// Reads the share that cold-started the app without consuming it. Safe
  /// before the stash is ready.
  Future<List<SharedMediaFile>> peekInitial() async {
    if (!_isSupported) return const [];
    _peekedInitial = await ReceiveSharingIntent.instance.getInitialMedia();
    return _peekedInitial!;
  }

  /// Call once `StashService.lifecycle == ready`. Idempotent.
  Future<void> start() async {
    if (_sub != null || !_isSupported) return;
    _sub = ReceiveSharingIntent.instance.getMediaStream().listen(
      _handle,
      onError: (Object e) =>
          debugPrint('ShareIntentService: media stream error: $e'),
    );
    // A cold-start share doesn't come through the stream.
    final initial =
        _peekedInitial ?? await ReceiveSharingIntent.instance.getInitialMedia();
    if (initial.isNotEmpty) {
      await _handle(initial);
    }
    // Otherwise the same initial share can resurface on a later cold start.
    ReceiveSharingIntent.instance.reset();
    _peekedInitial = null;
  }

  /// One share is one item: its text plus all its files.
  Future<void> _handle(List<SharedMediaFile> shared) async {
    final text = [
      for (final file in shared)
        if (file.type == SharedMediaType.text ||
            file.type == SharedMediaType.url)
          file.path,
    ].join('\n');
    final files = [
      for (final file in shared)
        if (file.type != SharedMediaType.text &&
            file.type != SharedMediaType.url)
          NewAttachment(
            name: file.path.split(Platform.pathSeparator).last,
            mimeType: file.mimeType ?? 'application/octet-stream',
            readBytes: File(file.path).readAsBytes,
            path: file.path,
          ),
    ];
    try {
      await _stash.items.addItem(text: text, files: files);
    } catch (e) {
      debugPrint(
        'ShareIntentService: failed to add shared item: ${describeError(e)}',
      );
    }
  }

  void dispose() {
    unawaited(_sub?.cancel());
    _sub = null;
  }
}
