// Wires Android's/iOS's "share to this app" intents into the stash — the
// receiving counterpart to `share_plus`'s outbound share (item_viewer.dart's
// Save button). See AndroidManifest.xml's intent-filters for what shows
// Stash in another app's share sheet in the first place.
import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:receive_sharing_intent/receive_sharing_intent.dart';

import '../utils/describe_error.dart';
import 'stash_service.dart';

class ShareIntentService {
  final StashService _stash;
  StreamSubscription<List<SharedMediaFile>>? _sub;

  /// Set by `peekInitial()`, consumed by `start()` — see their docs.
  List<SharedMediaFile>? _peekedInitial;

  ShareIntentService(this._stash);

  /// `receive_sharing_intent` only has Android/iOS backends — calling it on
  /// any other platform (Windows here) throws `MissingPluginException`
  /// trying to listen on its event channel, since nothing ever registered
  /// one there.
  bool get _isSupported => !kIsWeb && (Platform.isAndroid || Platform.isIOS);

  /// Reads whatever the OS handed this cold start (if the app was launched
  /// *by* a share, rather than already running when one arrived) — safe to
  /// call before the stash is ready, since it doesn't touch `_stash` at all,
  /// only the plugin's own one-shot getter. Callers use this to show the
  /// user their shared content immediately, without waiting on
  /// `StashService.bootstrap()`. Does *not* consume/reset the plugin's
  /// state — `start()` does that once the content's actually been added.
  Future<List<SharedMediaFile>> peekInitial() async {
    if (!_isSupported) return const [];
    _peekedInitial = await ReceiveSharingIntent.instance.getInitialMedia();
    return _peekedInitial!;
  }

  /// Call once `StashService.lifecycle == ready` — there's nowhere to put a
  /// shared item before then. Safe to call more than once; a second call is
  /// a no-op. Also a no-op on a platform this isn't supported on.
  Future<void> start() async {
    if (_sub != null || !_isSupported) return;
    _sub = ReceiveSharingIntent.instance.getMediaStream().listen(
      _handle,
      onError: (Object e) => debugPrint('ShareIntentService: media stream error: $e'),
    );
    // The app may have been cold-started *by* a share (rather than already
    // running when one arrived) — that first batch doesn't come through
    // the stream above. Reuse whatever `peekInitial()` already read (the
    // usual case, once `main.dart` is calling it early) rather than asking
    // the plugin again.
    final initial = _peekedInitial ?? await ReceiveSharingIntent.instance.getInitialMedia();
    if (initial.isNotEmpty) {
      await _handle(initial);
    }
    // Tells the plugin we're done with whatever it handed us either way —
    // otherwise the same initial share can resurface on a later cold start.
    ReceiveSharingIntent.instance.reset();
    _peekedInitial = null;
  }

  Future<void> _handle(List<SharedMediaFile> files) async {
    for (final file in files) {
      try {
        switch (file.type) {
          case SharedMediaType.text:
            await _stash.addTextItem(file.path);
          case SharedMediaType.url:
            await _stash.addLinkItem(file.path);
          case SharedMediaType.image:
          case SharedMediaType.video:
          case SharedMediaType.file:
            final bytes = await File(file.path).readAsBytes();
            await _stash.addFileItem(
              mimeType: file.mimeType ?? 'application/octet-stream',
              fileName: file.path.split(Platform.pathSeparator).last,
              bytes: bytes,
            );
        }
      } catch (e) {
        // No `BuildContext` reaches this far in the background — nothing
        // sensible to show the user. `StashService.lastError` (surfaced
        // elsewhere already) still ends up set for `_guarded`-wrapped
        // failures, so this isn't a silent black hole, just not an
        // immediate pop-up for a share that happened while backgrounded.
        debugPrint('ShareIntentService: failed to add shared item: ${describeError(e)}');
      }
    }
  }

  void dispose() {
    unawaited(_sub?.cancel());
    _sub = null;
  }
}
