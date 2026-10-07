// Pairing has two sides, both handled here:
//  - "Invite a device": this (already-paired) device shows its own accept
//    flow — scan (or paste) the new device's request code, get back a
//    response code carrying this stash's relay settings (`PairEnvelope`).
//  - "Join a stash": a fresh, unpaired device shows its own request code
//    (as a QR code) and waits for the response — which arrives on its own
//    (the accepting device delivers it via the relay, see
//    `StashService.pairingPollResponse`'s doc), with paste kept as a manual
//    fallback for when the relay round trip doesn't happen (offline, relay
//    distrust, or an older peer).
// Camera scanning (`qr_scanner_page.dart`) is optional and Android/iOS/
// macOS-only — paste still works everywhere, which keeps pairing usable on
// desktop, not just phone-to-phone.
import 'dart:async';
import 'dart:io' show Platform;

import 'package:device_info_plus/device_info_plus.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/services/stash_service.dart';
import '../../rust/api.dart' show PairAcceptResult;
import '../../core/utils/describe_error.dart';
import 'pair_envelope.dart';
import 'qr_scanner_page.dart';

/// Camera scanning is only wired up for `mobile_scanner`'s supported
/// platforms — Linux/Windows fall back to paste-only exactly as before.
bool get _cameraScanAvailable => !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

class PairingPage extends StatefulWidget {
  /// True while `StashService.lifecycle == joining` — this device has no
  /// group yet, so it shows only the "Join a stash" flow, as the app's root
  /// screen (see `main.dart`'s `_Root`). Navigation in and out of it is
  /// driven by the lifecycle, never pushed/popped imperatively.
  final bool joiningFresh;

  const PairingPage({super.key, this.joiningFresh = false});

  @override
  State<PairingPage> createState() => _PairingPageState();
}

class _PairingPageState extends State<PairingPage> {
  /// Undoes the local single-device setup `startUnpairedStash()` just
  /// created (see `StashService.cancelJoinAttempt`'s doc). The lifecycle
  /// switching to `needsOnboarding` is what takes this screen away.
  Future<void> _cancelJoin(BuildContext context) => context.read<StashService>().cancelJoinAttempt();

  @override
  Widget build(BuildContext context) {
    // Only a device with no stash of its own can join one: joining replaces
    // the group, so an already-set-up device shows just the invite side (to
    // join elsewhere, reset first — see Settings).
    if (!widget.joiningFresh) {
      return Scaffold(appBar: AppBar(title: const Text('Invite a device')), body: const _InviteTab());
    }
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
        body: const _JoinTab(),
      ),
    );
  }
}

/// Name this device offers to whoever accepts it, taken from the OS: the
/// computer name on desktop, manufacturer + model on Android (the
/// user-chosen device name isn't readable without a permission), the device
/// name on iOS (which Apple may report generically, e.g. "iPhone").
Future<String> suggestedDeviceName() async {
  const fallback = 'Unknown device';
  if (kIsWeb) return fallback;
  try {
    final info = DeviceInfoPlugin();
    String? name;
    if (Platform.isAndroid) {
      final a = await info.androidInfo;
      final maker = a.manufacturer.isEmpty ? '' : a.manufacturer[0].toUpperCase() + a.manufacturer.substring(1);
      name = a.model.toLowerCase().startsWith(maker.toLowerCase()) ? a.model : '$maker ${a.model}';
    } else if (Platform.isIOS) {
      name = (await info.iosInfo).name;
    } else if (Platform.isMacOS) {
      name = (await info.macOsInfo).computerName;
    } else if (Platform.isWindows) {
      name = (await info.windowsInfo).computerName;
    } else {
      name = Platform.localHostname;
    }
    name = name.trim();
    return name.isEmpty || name == 'localhost' ? fallback : name;
  } catch (_) {
    return fallback;
  }
}

/// A pairing code as a QR code plus a Copy button (the raw text is only ever
/// needed pasted somewhere, which Copy covers).
class _PairingCode extends StatelessWidget {
  final String code;

  const _PairingCode({required this.code});

  @override
  Widget build(BuildContext context) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          padding: const EdgeInsets.all(16),
          color: Colors.white,
          child: QrImageView(data: code, size: 240),
        ),
        const SizedBox(height: 8),
        TextButton.icon(
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: code));
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied to clipboard')));
            }
          },
          icon: const Icon(Icons.copy, size: 16),
          label: const Text('Copy code'),
        ),
      ],
    );
  }
}

/// A short status line under pairing UI: neutral, warning or error.
class _Notice extends StatelessWidget {
  final String text;
  final bool isError;

  const _Notice(this.text, {this.isError = false});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: isError ? scheme.errorContainer : scheme.secondaryContainer,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        textAlign: TextAlign.center,
        style: TextStyle(color: isError ? scheme.onErrorContainer : scheme.onSecondaryContainer),
      ),
    );
  }
}

/// Scan-first, paste-as-fallback: when camera scanning is available, "Scan
/// QR code" is the prominent primary action and the paste textbox starts
/// collapsed behind an "enter manually" toggle — scanning a QR someone is
/// physically holding up is faster and less error-prone than transcribing a
/// long code. On a platform with no camera support at all (desktop other
/// than macOS), the textbox is the only option, so it's simply always shown.
class _PasteField extends StatefulWidget {
  final String label;
  final Future<void> Function(PairEnvelope envelope) onSubmit;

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

  Future<void> _submitText(String text) async {
    final envelope = PairEnvelope.tryParse(text);
    if (envelope == null) {
      setState(() => _error = "That doesn't look like a pairing code.");
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await widget.onSubmit(envelope);
    } catch (e) {
      if (mounted) setState(() => _error = describeError(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _scan() async {
    final text = await Navigator.of(context).push<String>(MaterialPageRoute(builder: (_) => const QrScannerPage()));
    if (text != null) await _submitText(text);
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
          onPressed: _busy ? null : () => _submitText(_controller.text),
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
  final _name = TextEditingController();
  Uint8List? _deviceId;
  String? _responseCode;
  PairAcceptResult? _result;
  bool _finished = false;

  /// Set when the new device's request says it's on a different relay (or
  /// none) — automatic delivery can't reach it, so it must scan the code.
  String? _relayMismatch;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _accept(StashService service, PairEnvelope request) async {
    final result = await service.pairingAccept(request.bytes);
    final ownUrl = await service.relayUrl();
    final ownPassphrase = await service.relayPassphrase();
    String? mismatch;
    if (request.carriesRelayInfo && request.relayUrl != ownUrl) {
      mismatch = request.relayUrl == null
          ? 'The new device has no relay configured.'
          : 'The new device is using a different relay (${request.relayUrl}).';
      mismatch += ' Scan the code below on it.';
    }
    final deviceId = Uint8List.fromList(result.deviceId);
    final suggested = (request.deviceName ?? '').trim();
    _name.text = suggested.isEmpty ? 'Unknown device' : suggested;
    await service.setNickname(deviceId, _name.text);
    setState(() {
      _deviceId = deviceId;
      _result = result;
      _relayMismatch = mismatch;
      _responseCode = PairEnvelope(
        kind: PairEnvelopeKind.response,
        bytes: result.responseBytes,
        relayUrl: ownUrl,
        relayPassphrase: ownPassphrase,
      ).encode();
    });
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final result = _result;
    // The new device announced itself (no longer pending): the join worked,
    // so go back to the device list with a confirmation.
    final deviceId = _deviceId;
    if (deviceId != null && !_finished && !context.watch<StashService>().isPendingMember(deviceId)) {
      _finished = true;
      final name = _name.text.trim().isEmpty ? 'New device' : _name.text.trim();
      final navigator = Navigator.of(context);
      final messenger = ScaffoldMessenger.of(context);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        navigator.pop();
        messenger.showSnackBar(SnackBar(content: Text('$name joined the stash.')));
      });
    }
    final needsCode = _relayMismatch != null || (result != null && !result.relayDelivered);
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          _PasteField(label: 'Code from the new device', onSubmit: (envelope) => _accept(service, envelope)),
          if (result != null && _responseCode != null) ...[
            const SizedBox(height: 24),
            TextField(
              controller: _name,
              decoration: const InputDecoration(labelText: 'Device name', border: OutlineInputBorder()),
              onChanged: (value) => service.setNickname(_deviceId!, value),
            ),
            const SizedBox(height: 16),
            if (_relayMismatch != null)
              _Notice(_relayMismatch!, isError: true)
            else if (!result.relayDelivered)
              _Notice('Couldn\'t send automatically: ${result.relayError ?? 'unknown error'}', isError: true)
            else
              const _Notice('Sent. The new device will finish on its own.'),
            const SizedBox(height: 8),
            if (needsCode)
              _PairingCode(code: _responseCode!)
            else
              ExpansionTile(
                title: const Text('Show code instead'),
                shape: const Border(),
                collapsedShape: const Border(),
                children: [_PairingCode(code: _responseCode!)],
              ),
          ],
        ],
      ),
    );
  }
}

class _JoinTab extends StatefulWidget {
  const _JoinTab();

  @override
  State<_JoinTab> createState() => _JoinTabState();
}

class _JoinTabState extends State<_JoinTab> {
  static const _pollInterval = Duration(seconds: 2);

  String? _requestCode;
  String? _loadError;
  bool _done = false;
  Timer? _pollTimer;

  /// The most recent failure checking the relay for a response — shown
  /// rather than swallowed, so a wrong passphrase/URL doesn't look like an
  /// endless "waiting". Cleared by the next successful poll.
  String? _pollError;

  /// Set when an automatically delivered response arrived but couldn't be
  /// applied (e.g. a stale one from an earlier attempt).
  String? _applyError;

  /// Only consulted when `_hasRelay` — whether the manual scan/paste
  /// fallback section is shown. Starts collapsed: with a relay configured,
  /// the expected path is `_poll()` finishing this on its own.
  bool _showManualResponse = false;

  /// `null` while loading, then whether this device has a relay configured
  /// at all. Without one there's no automatic delivery to poll for, and
  /// scanning the other device's response code is the only path (which
  /// also hands this device the group's relay settings).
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
    try {
      final bytes = await service.pairingRequestBytes();
      final relayUrl = await service.relayUrl();
      final deviceName = await suggestedDeviceName();
      if (!mounted) return;
      setState(() {
        _requestCode = PairEnvelope(
          kind: PairEnvelopeKind.request,
          bytes: bytes,
          relayUrl: relayUrl,
          deviceName: deviceName,
        ).encode();
        _hasRelay = relayUrl != null;
      });
      if (_hasRelay!) _pollTimer = Timer.periodic(_pollInterval, (_) => _poll());
    } catch (e) {
      if (mounted) setState(() => _loadError = describeError(e));
    }
  }

  /// Checks whether an accepting device has already delivered a response via
  /// the relay (see `StashService.pairingPollResponse`'s doc). Keeps polling
  /// through failures (could be transient), but shows the latest one.
  Future<void> _poll() async {
    final service = context.read<StashService>();
    // Backing out detaches the handle before this screen is torn down; a tick
    // landing in that gap isn't a relay failure.
    if (!service.hasHandle) return;
    Uint8List? bytes;
    try {
      bytes = await service.pairingPollResponse();
      if (mounted && _pollError != null) setState(() => _pollError = null);
    } catch (e) {
      if (mounted && service.hasHandle) setState(() => _pollError = describeError(e));
      return;
    }
    if (bytes == null || !mounted || !service.hasHandle) return;
    _pollTimer?.cancel();
    try {
      await service.pairingApplyResponse(bytes);
      if (mounted) setState(() => _done = true);
    } catch (e) {
      // Polling stays stopped so it doesn't retry the same bad bytes; the
      // manual scan/paste path below is the way forward.
      if (mounted) {
        setState(() {
          _applyError = "Received a response but couldn't apply it: ${describeError(e)}";
          _showManualResponse = true;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    if (_done) {
      // Only visible for the "Join" tab on an already-open stash; a fresh
      // join switches straight to Home via the lifecycle.
      return const Center(
        child: Padding(
          padding: EdgeInsets.all(24),
          child: Text('Paired! Existing items will arrive with the next sync.'),
        ),
      );
    }
    if (_loadError != null) {
      return Padding(
        padding: const EdgeInsets.all(24),
        child: _Notice("Couldn't prepare a pairing request: $_loadError", isError: true),
      );
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (_requestCode == null) const CircularProgressIndicator() else _PairingCode(code: _requestCode!),
          const SizedBox(height: 16),
          if (_hasRelay == true) ...[
            const Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2)),
                SizedBox(width: 12),
                Flexible(child: Text('Waiting for another device to scan this...')),
              ],
            ),
            if (_pollError != null) ...[
              const SizedBox(height: 12),
              _Notice("Can't reach the relay: $_pollError", isError: true),
            ],
            if (_applyError != null) ...[const SizedBox(height: 12), _Notice(_applyError!, isError: true)],
            ExpansionTile(
              title: const Text('Other ways to join'),
              shape: const Border(),
              collapsedShape: const Border(),
              initiallyExpanded: _showManualResponse,
              children: [_joinPasteField(service)],
            ),
          ] else if (_hasRelay == false) ...[
            // No relay configured — there's no automatic delivery to wait
            // for, so scanning the response is the only path. It also
            // carries the group's relay settings, which this device adopts.
            const Text('Then scan the code the other device shows.', textAlign: TextAlign.center),
            const SizedBox(height: 12),
            _joinPasteField(service),
          ],
        ],
      ),
    );
  }

  Widget _joinPasteField(StashService service) => _PasteField(
    label: 'Code from the other device',
    onSubmit: (envelope) async {
      _pollTimer?.cancel();
      await service.pairingApplyResponse(
        envelope.bytes,
        relayUrl: envelope.relayUrl,
        relayPassphrase: envelope.relayPassphrase,
      );
      if (mounted) setState(() => _done = true);
    },
  );
}
