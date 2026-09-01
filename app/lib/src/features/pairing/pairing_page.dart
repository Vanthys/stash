// Pairing has two sides, both handled here:
//  - "Invite a device": this (already-paired) device shows its own accept
//    flow — paste (or scan) the new device's request bytes, get back
//    response bytes.
//  - "Join a stash": a fresh, unpaired device shows its own request bytes
//    (as a QR code) and waits for the response — which arrives on its own
//    (the accepting device delivers it via the relay, see
//    `StashService.pairingPollResponse`'s doc), with paste kept as a manual
//    fallback for when the relay round trip doesn't happen (offline, relay
//    distrust, or an older peer).
// Camera scanning (`qr_scanner_page.dart`) is optional and Android/iOS/
// macOS-only — paste still works everywhere, which keeps pairing usable on
// desktop, not just phone-to-phone.
import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import '../home/home_page.dart';
import '../onboarding/onboarding_page.dart';
import 'qr_scanner_page.dart';

/// Camera scanning is only wired up for `mobile_scanner`'s supported
/// platforms — Linux/Windows fall back to paste-only exactly as before.
bool get _cameraScanAvailable => !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

class PairingPage extends StatefulWidget {
  /// True right after `startUnpairedStash()` — this device has no group yet
  /// and should open straight on the "Join a stash" tab.
  final bool joiningFresh;

  const PairingPage({super.key, this.joiningFresh = false});

  @override
  State<PairingPage> createState() => _PairingPageState();
}

class _PairingPageState extends State<PairingPage> with SingleTickerProviderStateMixin {
  TabController? _tab;

  @override
  void initState() {
    super.initState();
    // `joiningFresh` means this device just called `startUnpairedStash()`
    // specifically to join someone else's stash — it has nothing of its own
    // to invite anyone into, so "Invite a device" doesn't make sense here
    // and is dropped entirely rather than just defaulted away from (no tab
    // bar at all, not a two-tab bar pre-selected to the second tab).
    if (!widget.joiningFresh) {
      _tab = TabController(length: 2, vsync: this);
    }
  }

  @override
  void dispose() {
    _tab?.dispose();
    super.dispose();
  }

  /// Undoes the local single-device setup `startUnpairedStash()` just
  /// created (see `StashService.cancelJoinAttempt`'s doc) and returns to
  /// onboarding — only reachable before pairing succeeds (see `_JoinTab`'s
  /// `onPaired`, which replaces this whole route once it does, taking the
  /// cancel button with it).
  Future<void> _cancelJoin(BuildContext context) async {
    await context.read<StashService>().cancelJoinAttempt();
    if (context.mounted) {
      Navigator.of(context).pushReplacement(MaterialPageRoute(builder: (_) => const OnboardingPage()));
    }
  }

  @override
  Widget build(BuildContext context) {
    if (widget.joiningFresh) {
      return PopScope(
        canPop: false,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _cancelJoin(context);
        },
        child: Scaffold(
          appBar: AppBar(
            title: const Text('Join a stash'),
            leading: IconButton(
              icon: const Icon(Icons.arrow_back),
              tooltip: 'Cancel',
              onPressed: () => _cancelJoin(context),
            ),
          ),
          body: _JoinTab(
            onPaired: () =>
                Navigator.of(context).pushReplacement(MaterialPageRoute(builder: (_) => const HomePage())),
          ),
        ),
      );
    }
    return Scaffold(
      appBar: AppBar(
        title: const Text('Pairing'),
        bottom: TabBar(
          controller: _tab,
          tabs: const [
            Tab(text: 'Invite a device'),
            Tab(text: 'Join a stash'),
          ],
        ),
      ),
      body: TabBarView(
        controller: _tab,
        children: const [_InviteTab(), _JoinTab()],
      ),
    );
  }
}

/// Shows scanned/pasted bytes as both a QR code and selectable base64 text.
class _BytesCode extends StatelessWidget {
  final Uint8List bytes;
  final String caption;

  const _BytesCode({required this.bytes, required this.caption});

  @override
  Widget build(BuildContext context) {
    final b64 = base64Encode(bytes);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(caption, style: Theme.of(context).textTheme.labelLarge),
        const SizedBox(height: 12),
        Container(
          padding: const EdgeInsets.all(16),
          color: Colors.white,
          child: QrImageView(data: b64, size: 220),
        ),
        const SizedBox(height: 12),
        SelectableText(b64, textAlign: TextAlign.center, style: const TextStyle(fontFamily: 'monospace', fontSize: 11)),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: b64));
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied to clipboard')));
            }
          },
          icon: const Icon(Icons.copy, size: 16),
          label: const Text('Copy'),
        ),
      ],
    );
  }
}

/// Scan-first, paste-as-fallback: when camera scanning is available, "Scan
/// QR code" is the prominent primary action and the paste textbox starts
/// collapsed behind an "enter manually" toggle — scanning a QR someone is
/// physically holding up is faster and less error-prone than transcribing a
/// base64 blob. On a platform with no camera support at all (desktop other
/// than macOS), the textbox is the only option, so it's simply always shown.
class _PasteField extends StatefulWidget {
  final String label;
  final Future<void> Function(Uint8List bytes) onSubmit;

  const _PasteField({required this.label, required this.onSubmit});

  @override
  State<_PasteField> createState() => _PasteFieldState();
}

class _PasteFieldState extends State<_PasteField> {
  final _controller = TextEditingController();
  bool _busy = false;
  String? _error;
  late bool _manualExpanded = !_cameraScanAvailable;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _submitBytes(Uint8List bytes) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onSubmit(bytes);
    } catch (e) {
      setState(() => _error = describeError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submitPasted() async {
    try {
      await _submitBytes(base64Decode(_controller.text.trim()));
    } catch (e) {
      // base64Decode itself can throw before _submitBytes's try/catch is
      // reached — still needs to land in the same error slot.
      if (mounted) setState(() => _error = describeError(e));
    }
  }

  Future<void> _scan() async {
    final bytes = await Navigator.of(context).push<Uint8List>(MaterialPageRoute(builder: (_) => const QrScannerPage()));
    if (bytes != null) await _submitBytes(bytes);
  }

  Widget get _manualField => Column(
    mainAxisSize: MainAxisSize.min,
    children: [
      TextField(
        controller: _controller,
        minLines: 3,
        maxLines: 6,
        decoration: InputDecoration(labelText: widget.label, border: const OutlineInputBorder()),
      ),
      const SizedBox(height: 8),
      SizedBox(
        width: double.infinity,
        child: FilledButton(
          onPressed: _busy ? null : _submitPasted,
          child: _busy ? const CircularProgressIndicator() : const Text('Submit'),
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final error = _error == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
          );

    if (!_cameraScanAvailable) {
      return Column(mainAxisSize: MainAxisSize.min, children: [_manualField, error]);
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        SizedBox(
          width: double.infinity,
          child: FilledButton.icon(
            onPressed: _busy ? null : _scan,
            icon: const Icon(Icons.qr_code_scanner),
            label: const Text('Scan QR code'),
          ),
        ),
        const SizedBox(height: 4),
        TextButton(
          onPressed: () => setState(() => _manualExpanded = !_manualExpanded),
          child: Text(_manualExpanded ? 'Hide manual entry' : 'Enter ${widget.label.toLowerCase()} manually instead'),
        ),
        if (_manualExpanded) ...[const SizedBox(height: 4), _manualField],
        error,
      ],
    );
  }
}

class _InviteTab extends StatefulWidget {
  const _InviteTab();

  @override
  State<_InviteTab> createState() => _InviteTabState();
}

class _InviteTabState extends State<_InviteTab> {
  Uint8List? _responseBytes;

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          const Text(
            "Paste the request bytes shown on the new device's \"Join a stash\" tab.",
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: 16),
          _PasteField(
            label: 'Request bytes',
            onSubmit: (bytes) async {
              final response = await service.pairingAccept(bytes);
              setState(() => _responseBytes = response);
            },
          ),
          if (_responseBytes != null) ...[
            const SizedBox(height: 32),
            const Text(
              "Sent automatically - the new device should finish on its own. "
              "If it doesn't, send it this manually:",
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 12),
            _BytesCode(bytes: _responseBytes!, caption: 'Response bytes'),
          ],
        ],
      ),
    );
  }
}

class _JoinTab extends StatefulWidget {
  /// Called once pairing actually succeeds — `null` when this tab is shown
  /// alongside "Invite a device" (an already-paired device has somewhere
  /// real to go already; nothing to navigate to). When set, the caller owns
  /// navigating away — see `PairingPage`'s `joiningFresh` branch, which
  /// replaces the whole route with [HomePage].
  final VoidCallback? onPaired;

  const _JoinTab({this.onPaired});

  @override
  State<_JoinTab> createState() => _JoinTabState();
}

class _JoinTabState extends State<_JoinTab> {
  static const _pollInterval = Duration(seconds: 2);

  Uint8List? _requestBytes;
  bool _done = false;
  Timer? _pollTimer;

  /// Only consulted when `_hasRelay` — whether the manual scan/paste
  /// fallback section is shown. Starts collapsed: with a relay configured,
  /// the expected path is `_poll()` finishing this on its own.
  bool _showManualResponse = false;

  /// `null` while loading, then whether this device has a relay configured
  /// at all. Drives two things: whether polling for an automatically
  /// delivered response is worth starting in the first place (with
  /// `MailboxClient::disabled()` on the Rust side, every poll would just
  /// fail immediately — see `docs/roadmap.md`'s "Relay choice" item), and
  /// whether the manual scan/paste section defaults to a collapsed
  /// fallback (relay configured: auto-delivery is the expected path) or
  /// shown directly (no relay: it's the *only* path, scanning the other
  /// device's QR still works with no network at all).
  bool? _hasRelay;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _pollTimer?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    final service = context.read<StashService>();
    final bytesFuture = service.pairingRequestBytes();
    final relayUrlFuture = service.relayUrl();
    final bytes = await bytesFuture;
    final relayUrl = await relayUrlFuture;
    if (!mounted) return;
    setState(() {
      _requestBytes = bytes;
      _hasRelay = relayUrl != null;
    });
    if (_hasRelay!) _pollTimer = Timer.periodic(_pollInterval, (_) => _poll());
  }

  /// Checks whether an accepting device has already delivered a response via
  /// the relay (see `StashService.pairingPollResponse`'s doc). Failures here
  /// (relay unreachable, offline) are expected and transient during
  /// background polling — swallowed rather than surfaced, since the manual
  /// paste field below is always right there as a fallback either way.
  Future<void> _poll() async {
    final service = context.read<StashService>();
    Uint8List? bytes;
    try {
      bytes = await service.pairingPollResponse();
    } catch (_) {
      return;
    }
    if (bytes == null || !mounted) return;
    _pollTimer?.cancel();
    try {
      await service.pairingApplyResponse(bytes);
      if (mounted) {
        setState(() => _done = true);
        widget.onPaired?.call();
      }
    } catch (_) {
      // Leave the paste field as the fallback if this specific response
      // somehow didn't apply (e.g. a stale one from a previous attempt) —
      // polling stays stopped so it doesn't retry the same bad bytes.
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    if (_done) {
      return const Center(
        child: Padding(
          padding: EdgeInsets.all(24),
          child: Text('Paired! Pull to sync on the home page to fetch the group\'s existing items.'),
        ),
      );
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (_requestBytes == null)
            const CircularProgressIndicator()
          else
            _BytesCode(bytes: _requestBytes!, caption: 'Show this to an existing device'),
          const SizedBox(height: 24),
          if (_requestBytes != null) ...[
            const Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2)),
                SizedBox(width: 12),
                Text('Waiting for a device to accept...'),
              ],
            ),
            const SizedBox(height: 16),
          ],
          if (_hasRelay == true) ...[
            const Text('Waiting for automatic response...'),
            const SizedBox(height: 12),
            TextButton(
              onPressed: () => setState(() => _showManualResponse = !_showManualResponse),
              child: Text(_showManualResponse ? 'Hide manual entry' : 'Having trouble? Provide it manually'),
            ),
            if (_showManualResponse) ...[
              const SizedBox(height: 8),
              _joinPasteField(service),
            ],
          ] else if (_hasRelay == false) ...[
            // No relay configured — there's no automatic delivery to wait
            // for at all, so the scan/paste step isn't an optional
            // fallback, it's the only path. Scanning the other device's QR
            // still needs no network, only paste does.
            const Text('No relay configured — scan the response QR shown on the other device, or paste it below.'),
            const SizedBox(height: 16),
            _joinPasteField(service),
          ],
        ],
      ),
    );
  }

  Widget _joinPasteField(StashService service) => _PasteField(
    label: 'Response bytes',
    onSubmit: (bytes) async {
      _pollTimer?.cancel();
      await service.pairingApplyResponse(bytes);
      setState(() => _done = true);
      widget.onPaired?.call();
    },
  );
}
