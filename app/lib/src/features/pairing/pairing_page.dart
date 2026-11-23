import 'dart:async';
import 'dart:io' show Platform;

import 'package:device_info_plus/device_info_plus.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../../core/widgets/title_bar.dart';
import '../../core/services/stash_service.dart';
import '../../core/utils/describe_error.dart';
import 'nearby_pairing.dart';
import 'pair_envelope.dart';
import 'qr_scanner_page.dart';

/// Platforms supported by `flutter_zxing`.
bool get _cameraScanAvailable =>
    !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

/// Invites a device into this stash. Joining happens in onboarding.
class PairingPage extends StatelessWidget {
  /// A pending device's request code, accepted again to show a fresh response.
  final String? retryRequest;

  const PairingPage({super.key, this.retryRequest});

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: StashAppBar(title: const Text('Invite a device')),
      body: InvitePanel(
        retryRequest: retryRequest,
        onJoined: (name) {
          final messenger = ScaffoldMessenger.of(context);
          Navigator.of(context).pop();
          messenger.showSnackBar(
            SnackBar(content: Text('$name joined the stash.')),
          );
        },
      ),
    );
  }
}

/// On Android the user-chosen device name needs a permission, so this uses manufacturer + model.
Future<String> suggestedDeviceName() async {
  const fallback = 'Unknown device';
  if (kIsWeb) return fallback;
  try {
    final info = DeviceInfoPlugin();
    String? name;
    if (Platform.isAndroid) {
      final a = await info.androidInfo;
      final maker = a.manufacturer.isEmpty
          ? ''
          : a.manufacturer[0].toUpperCase() + a.manufacturer.substring(1);
      name = a.model.toLowerCase().startsWith(maker.toLowerCase())
          ? a.model
          : '$maker ${a.model}';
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
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('Copied to clipboard')),
              );
            }
          },
          icon: const Icon(Icons.copy, size: 16),
          label: const Text('Copy code'),
        ),
      ],
    );
  }
}

/// Between the nearby section and the code-based ways to pair.
class _OrUseACode extends StatelessWidget {
  const _OrUseACode();

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 24),
      child: Row(
        children: [
          const Expanded(child: Divider()),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Text(
              'Or use a code',
              style: Theme.of(context).textTheme.labelLarge,
            ),
          ),
          const Expanded(child: Divider()),
        ],
      ),
    );
  }
}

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
        style: TextStyle(
          color: isError
              ? scheme.onErrorContainer
              : scheme.onSecondaryContainer,
        ),
      ),
    );
  }
}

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
    final text = await Navigator.of(context)
        .push<String>(MaterialPageRoute(builder: (_) => const QrScannerPage()));
    if (text != null) await _submitText(text);
  }

  Widget get _manualField => Column(
    mainAxisSize: MainAxisSize.min,
    children: [
      TextField(
        controller: _controller,
        minLines: 3,
        maxLines: 6,
        decoration: InputDecoration(
          labelText: widget.label,
          border: const OutlineInputBorder(),
        ),
      ),
      const SizedBox(height: 8),
      SizedBox(
        width: double.infinity,
        child: FilledButton(
          onPressed: _busy ? null : () => _submitText(_controller.text),
          child: _busy
              ? const CircularProgressIndicator()
              : const Text('Submit'),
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
            child: Text(
              _error!,
              style: TextStyle(color: Theme.of(context).colorScheme.error),
            ),
          );

    if (!_cameraScanAvailable) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        children: [_manualField, error],
      );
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
          child: Text(
            _manualExpanded
                ? 'Hide manual entry'
                : 'Enter ${widget.label.toLowerCase()} manually instead',
          ),
        ),
        if (_manualExpanded) ...[const SizedBox(height: 4), _manualField],
        error,
      ],
    );
  }
}

/// Nearby devices waiting to join, and the code-based ways to invite one.
class InvitePanel extends StatefulWidget {
  final String? retryRequest;

  /// Once the device joined, with the name it goes by. Called once.
  final void Function(String name) onJoined;

  const InvitePanel({super.key, this.retryRequest, required this.onJoined});

  @override
  State<InvitePanel> createState() => _InvitePanelState();
}

class _InvitePanelState extends State<InvitePanel> {
  final _name = TextEditingController();
  String? _deviceId;

  /// For a new device on another relay or none, which scans it.
  String? _responseCode;
  bool _finished = false;

  /// Why the new device has to scan [_responseCode].
  String? _relayMismatch;

  /// The code being paired by comparing codes, for [_useResponseCode].
  PairEnvelope? _codeRequest;
  String? _fallbackError;

  String? _retryError;

  late final DevicesModel _devices = context.read<DevicesModel>();

  @override
  void initState() {
    super.initState();
    _devices.addListener(_checkJoined);
    final retry = widget.retryRequest;
    if (retry != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _acceptAgain(retry));
    }
  }

  Future<void> _acceptAgain(String code) async {
    // Backing out before the first frame disposes this screen.
    if (!mounted) return;
    final request = PairEnvelope.tryParse(code);
    if (request == null) {
      setState(() => _retryError = "That doesn't look like a pairing code.");
      return;
    }
    try {
      await _acceptByResponseCode(context.read<StashService>(), request);
    } catch (e) {
      if (mounted) setState(() => _retryError = describeError(e));
    }
  }

  @override
  void dispose() {
    _devices.removeListener(_checkJoined);
    _name.dispose();
    super.dispose();
  }

  /// No longer pending means the new device announced itself.
  void _checkJoined() {
    final deviceId = _deviceId;
    if (deviceId == null || _finished || _devices.isPendingMember(deviceId)) {
      return;
    }
    _finished = true;
    widget.onJoined(
      _name.text.trim().isEmpty ? 'New device' : _name.text.trim(),
    );
  }

  void _admitted(String name) {
    if (_finished) return;
    _finished = true;
    widget.onJoined(name);
  }

  /// On one relay, both devices show a code to compare before anything is
  /// admitted. Otherwise the new device scans a response code.
  Future<void> _accept(StashService service, PairEnvelope request) async {
    final ownUrl = service.relayUrl;
    if (ownUrl != null && request.relayUrl == ownUrl) {
      final suggested = (request.deviceName ?? '').trim();
      setState(() {
        _codeRequest = request;
        _fallbackError = null;
      });
      await context.read<NearbyModel>().pairByCode(
        request.bytes,
        suggested.isEmpty ? null : suggested,
      );
      return;
    }
    await _acceptByResponseCode(service, request);
  }

  /// The same relay URL doesn't mean the new device can read it, e.g.
  /// without the passphrase. A response code carries this device's.
  Future<void> _useResponseCode() async {
    final request = _codeRequest;
    if (request == null) return;
    final service = context.read<StashService>();
    final nearby = context.read<NearbyModel>();
    try {
      if (nearby.pairing) await nearby.cancel();
      await _acceptByResponseCode(service, request);
    } catch (e) {
      if (mounted) setState(() => _fallbackError = describeError(e));
    }
  }

  Future<void> _acceptByResponseCode(
    StashService service,
    PairEnvelope request,
  ) async {
    final result = await service.devices.pairingAccept(
      request.bytes,
      requestCode: request.encode(),
    );
    final ownUrl = service.relayUrl;
    String? mismatch;
    if (request.relayUrl == ownUrl) {
      mismatch =
          "If the new device can't reach this relay, for example without "
          'its passphrase, it uses this code instead.';
    } else {
      mismatch = request.relayUrl == null
          ? 'The new device has no relay configured.'
          : ownUrl == null
          ? "This device has no relay, so the new device can't reach it there."
          : 'The new device is using a different relay (${request.relayUrl}).';
    }
    final deviceId = result.deviceId;
    final suggested = (request.deviceName ?? '').trim();
    // Accepting again keeps a name the user already gave it.
    final name =
        service.devices.nicknameFor(deviceId) ??
        (suggested.isEmpty ? 'Unknown device' : suggested);
    await service.devices.setNickname(deviceId, name);
    if (!mounted) return;
    _name.text = name;
    setState(() {
      _deviceId = deviceId;
      _relayMismatch = mismatch;
      _responseCode = PairEnvelope(
        kind: PairEnvelopeKind.response,
        bytes: result.responseBytes,
      ).encode();
    });
    // It may have announced itself already.
    _checkJoined();
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final nearby = context.watch<NearbyModel>();
    final responseCode = _responseCode;
    final choosing = widget.retryRequest == null && responseCode == null;
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (choosing) ...[
            NearbyInviteSection(onAdmitted: _admitted),
            const _OrUseACode(),
            if (nearby.pairing && nearby.byCode) ...[
              PairingCodeCard(
                nearby: nearby,
                title: nearby.peerName == null
                    ? 'Connecting...'
                    : 'Pairing with "${nearby.peerName}"',
              ),
              // Until both show a code: the new device may not reach the relay.
              if (nearby.code == null) _ShowResponseCode(_useResponseCode),
            ] else ...[
              _PasteField(
                label: 'Code from the new device',
                onSubmit: (envelope) => _accept(service, envelope),
              ),
              if (nearby.failedByCode && nearby.failure != null) ...[
                const SizedBox(height: 12),
                _Notice(nearby.failure!, isError: true),
                if (_codeRequest != null) _ShowResponseCode(_useResponseCode),
              ],
            ],
            if (_fallbackError != null) ...[
              const SizedBox(height: 12),
              _Notice(_fallbackError!, isError: true),
            ],
          ] else if (_retryError != null)
            _Notice("Couldn't show the code again: $_retryError", isError: true)
          else if (responseCode == null)
            const CircularProgressIndicator()
          else ...[
            TextField(
              controller: _name,
              decoration: const InputDecoration(
                labelText: 'Device name',
                border: OutlineInputBorder(),
              ),
              onChanged: (value) =>
                  service.devices.setNickname(_deviceId!, value),
            ),
            const SizedBox(height: 16),
            _Notice(
              '${_relayMismatch ?? 'The new device has to scan this code.'} '
              'Scan the code below on it. It works only with the code you '
              'scanned, and moves the new device to this relay.',
            ),
            const SizedBox(height: 8),
            _PairingCode(code: responseCode),
          ],
        ],
      ),
    );
  }
}

/// Falls back from comparing codes to a response code the new device scans.
class _ShowResponseCode extends StatelessWidget {
  final VoidCallback onPressed;

  const _ShowResponseCode(this.onPressed);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: TextButton.icon(
        onPressed: onPressed,
        icon: const Icon(Icons.qr_code),
        label: const Text('Show a code for the new device to scan instead'),
      ),
    );
  }
}

/// This device's side of joining: nearby, or by code. The lifecycle moves
/// on once it joined.
class JoinPanel extends StatefulWidget {
  const JoinPanel({super.key});

  @override
  State<JoinPanel> createState() => _JoinPanelState();
}

class _JoinPanelState extends State<JoinPanel> {
  /// A code is accepted for 15 minutes, so a fresh one replaces it before then.
  static const _refreshEvery = Duration(minutes: 10);

  String? _requestCode;
  String? _deviceName;
  String? _loadError;
  bool _done = false;
  Timer? _refresh;

  /// Null while loading.
  bool? _hasRelay;

  late final NearbyModel _nearby = context.read<NearbyModel>();

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _refresh?.cancel();
    unawaited(_nearby.stopListeningForCode());
    super.dispose();
  }

  Future<void> _load() async {
    final service = context.read<StashService>();
    try {
      final deviceName = await suggestedDeviceName();
      if (!mounted) return;
      setState(() {
        _deviceName = deviceName;
        _hasRelay = service.relayUrl != null;
      });
      await _showCode();
      // Left meanwhile: dispose() already ran and would miss these.
      if (!mounted) return;
      _refresh = Timer.periodic(_refreshEvery, (_) => _showCode());
      if (_hasRelay!) await _nearby.listenForCode();
    } catch (e) {
      if (mounted) setState(() => _loadError = describeError(e));
    }
  }

  Future<void> _showCode() async {
    final service = context.read<StashService>();
    if (!service.hasHandle) return;
    final bytes = await service.pairingRequestBytes();
    if (!mounted) return;
    setState(() {
      _requestCode = PairEnvelope(
        kind: PairEnvelopeKind.request,
        bytes: bytes,
        relayUrl: service.relayUrl,
        deviceName: _deviceName,
      ).encode();
    });
  }

  @override
  Widget build(BuildContext context) {
    final service = context.read<StashService>();
    final nearby = context.watch<NearbyModel>();
    if (_done) {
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
        child: _Notice(
          "Couldn't prepare a pairing request: $_loadError",
          isError: true,
        ),
      );
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: Column(
        children: [
          if (_deviceName != null) ...[
            NearbyJoinSection(name: _deviceName!),
            const _OrUseACode(),
          ],
          if (nearby.pairing && nearby.byCode)
            PairingCodeCard(nearby: nearby, title: 'A device scanned this code')
          else if (_requestCode == null)
            const CircularProgressIndicator()
          else
            _PairingCode(code: _requestCode!),
          const SizedBox(height: 16),
          if (nearby.failedByCode && nearby.failure != null) ...[
            _Notice(nearby.failure!, isError: true),
            const SizedBox(height: 12),
          ],
          if (_hasRelay == true) ...[
            if (!nearby.pairing)
              const Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                  SizedBox(width: 12),
                  Flexible(
                    child: Text('Waiting for another device to scan this...'),
                  ),
                ],
              ),
            ExpansionTile(
              title: const Text('Other ways to join'),
              shape: const Border(),
              collapsedShape: const Border(),
              children: [
                const Text(
                  'If the other device is on another relay, it shows a code '
                  'instead. Scan that one here.',
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 12),
                _joinPasteField(service),
              ],
            ),
          ] else if (_hasRelay == false) ...[
            const Text(
              'Then scan the code the other device shows.',
              textAlign: TextAlign.center,
            ),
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
      await service.pairingApplyResponse(envelope.bytes);
      if (mounted) setState(() => _done = true);
    },
  );
}
